//! Thread-local OpenGL texture cache for WebRender external images.
//!
//! Stores textures as `DocumentId -> ExternalImageId -> TextureEntry`. The id of a texture is the
//! number of the image key its display lists name ([`texture_id_of`]): what a list draws is asked
//! for under the id it was sent with, for as long as the key lives. Old textures are evicted once
//! their epoch falls behind. Uses `thread_local!` because OpenGL contexts are single-threaded.

use std::cell::RefCell;

use azul_core::{
    gl::Texture,
    hit_test::DocumentId,
    resources::{Epoch, ExternalImageId, ImageKey},
    OrderedMap,
};

/// The id under which the renderer asks for the texture of `key`.
///
/// The number of every image key, an image's own and a slot's, comes from one counter of the
/// process: no two pictures share an id, not of two nodes, not of two windows. (An id made from a
/// node's place in its DOM was the same in every window, and another one after a rebuild that
/// moved the node, while the lists went on naming the key they had.)
pub(crate) const fn texture_id_of(key: ImageKey) -> ExternalImageId {
    ExternalImageId { inner: key.key }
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
                // (0 is no texture: a driver out of memory answers it.)
                if entry.texture.texture_id == 0 {
                    return None;
                }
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
    fn two_slot_keys_have_two_ids_and_an_image_has_the_id_its_key_says() {
        use azul_core::resources::{image_ref_hash_to_external_image_id, ImageRefHash};

        let one = ImageKey::unique_image_slot(IdNamespace(1));
        let other = ImageKey::unique_image_slot(IdNamespace(2));
        assert_ne!(texture_id_of(one), texture_id_of(other), "whatever the window");
        // A picture of its own is registered under its hash, as key and as id.
        let own = ImageKey {
            namespace: IdNamespace(1),
            key: 77,
        };
        assert_eq!(
            texture_id_of(own),
            image_ref_hash_to_external_image_id(ImageRefHash { inner: 77 })
        );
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

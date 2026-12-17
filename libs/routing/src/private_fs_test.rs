#[cfg(unix)]
use crate::{
    cache::{Entry, ResponseCache},
    offline::{self, Area, OfflineArea},
    router::TileSource,
    source::{tile_file, CachedTiles, MemoryTiles},
    tile::TileId,
};

#[cfg(unix)]
#[path = "../../storage/src/umask_child.rs"]
mod umask_child;

#[cfg(unix)]
#[test]
fn a_fetched_tile_is_0600_in_folders_of_0700_under_umask_002() {
    use umask_child::{assert_private_tree, mode_bits, under_umask_002};

    under_umask_002(
        module_path!(),
        "a_fetched_tile_is_0600_in_folders_of_0700_under_umask_002",
        |base| {
            let tile = TileId { z: 12, x: 2200, y: 1343 };
            let mut source = MemoryTiles::default();
            source.tiles.insert(tile, b"tile".to_vec());
            let root = base.join("routing");
            let cache = CachedTiles::new(source, Some(root.clone()), 1 << 20);
            cache.fetch(tile).unwrap();
            let file = tile_file(&root, tile);
            assert_eq!(mode_bits(&file), 0o600, "the tile file");
            assert_eq!(mode_bits(file.parent().unwrap()), 0o700, "the folder of the column");
            assert_eq!(mode_bits(&root), 0o700, "the routing folder");
            assert_private_tree(&root);
        },
    );
}

#[cfg(unix)]
#[test]
fn the_offline_pin_is_0600_and_a_second_pin_keeps_one_file_under_umask_002() {
    use umask_child::{entry_names, mode_bits, under_umask_002};

    under_umask_002(
        module_path!(),
        "the_offline_pin_is_0600_and_a_second_pin_keeps_one_file_under_umask_002",
        |base| {
            let cache = base.join("cache");
            let mut area = OfflineArea {
                name: "Monaco".to_string(),
                area: Area { south: 43.72, west: 7.40, north: 43.76, east: 7.44 },
                tiles: Vec::new(),
                bytes: 1,
            };
            let first = offline::pin(&cache, &area).unwrap();
            area.bytes = 2;
            let second = offline::pin(&cache, &area).unwrap();
            assert_eq!(first, second);
            assert_eq!(mode_bits(&second), 0o600, "the pin file");
            let folder = second.parent().unwrap();
            assert_eq!(mode_bits(folder), 0o700, "the folder of the areas");
            assert_eq!(mode_bits(&cache), 0o700, "the tile cache folder");
            assert_eq!(entry_names(folder).len(), 1, "one file for the area");
        },
    );
}

#[cfg(unix)]
#[test]
fn a_kept_answer_is_one_file_of_0600_in_a_folder_of_0700_under_umask_002() {
    use umask_child::{assert_private_tree, entry_names, mode_bits, under_umask_002};

    under_umask_002(
        module_path!(),
        "a_kept_answer_is_one_file_of_0600_in_a_folder_of_0700_under_umask_002",
        |base| {
            let dir = base.join("answers");
            let cache = ResponseCache::new(Some(dir.clone()), 4, 1 << 20);
            cache.put("route car", Entry::new(b"answer".to_vec(), 1_000, 60));
            assert_eq!(mode_bits(&dir), 0o700, "the folder of the answers");
            assert_eq!(entry_names(&dir).len(), 1, "the part file is renamed to the answer file");
            assert_private_tree(&dir);
        },
    );
}

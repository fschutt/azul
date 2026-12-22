//! The kernel's memory settings for a storage node, scaled to its RAM. init applies them at boot
//! (`init::sysctls`); they live here, next to the budget that counts on them, so both read the
//! same numbers and the tests run on any machine.

use super::budget::min_free_bytes;

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// Where the transparent huge pages policy is set, when the kernel has them.
pub const THP_ENABLED: &str = "/sys/kernel/mm/transparent_hugepage/enabled";
/// The policy: never. The object cache's limit is its bytes; huge pages would let khugepaged
/// collapse its half-used heap pages into 2 MiB ones (memory the budget does not see) and stall
/// allocations at 10 Gbit with compaction. 64 KiB blocks gain little from fewer TLB misses.
pub const THP_POLICY: &str = "never";

/// The `vm.*` sysctls for a machine with `mem_total` bytes of RAM, each with its reason:
///
/// - `vm.min_free_kbytes`: the free-page floor ([`min_free_bytes`]), for network buffers that are
///   allocated where nothing can be reclaimed.
/// - `vm.watermark_scale_factor` 100: kswapd starts reclaiming page cache 1 % of the RAM above
///   that floor (the default is 0.1 %), so a 10 Gbit burst finds free pages instead of stalling
///   s3d's threads in direct reclaim.
/// - `vm.vfs_cache_pressure` 50: inodes and dentries (XFS's volume files, the indexes) are
///   reclaimed at half the rate of page cache; they are small and every read needs them.
/// - `vm.dirty_background_bytes`: writeback starts at 1/256 of the RAM (64 to 512 MiB), early,
///   so the disks write steadily.
/// - `vm.dirty_bytes`: a writer is throttled from 1/32 of the RAM (512 MiB to 4 GiB), above what
///   the twelve disks' write queues hold (12 x 64 MiB), so the shard writers are not held up
///   before their own sync. Bounded, so a sync of everything stays a few seconds. The data-loss
///   window does not change: s3d syncs every batch before it acknowledges a write.
///
/// No `vm.swappiness`: the kernel has no swap (`CONFIG_SWAP=n`), so the object cache is never
/// paged out and memory is only ever balanced against the page cache.
pub fn vm_settings(mem_total: u64) -> Vec<(&'static str, String)> {
    let dirty_background = (mem_total / 256).clamp(64 * MIB, 512 * MIB);
    let dirty = (mem_total / 32).clamp(512 * MIB, 4 * GIB);
    vec![
        (
            "vm.min_free_kbytes",
            (min_free_bytes(mem_total).get() / 1024).to_string(),
        ),
        ("vm.watermark_scale_factor", "100".to_string()),
        ("vm.vfs_cache_pressure", "50".to_string()),
        ("vm.dirty_background_bytes", dirty_background.to_string()),
        ("vm.dirty_bytes", dirty.to_string()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(mem: u64, key: &str) -> u64 {
        vm_settings(mem)
            .into_iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.parse().unwrap())
            .unwrap()
    }

    #[test]
    fn the_dirty_limits_grow_with_the_ram_and_stay_bounded() {
        // a 4 GiB VM keeps the limits it always had
        assert_eq!(get(4 * GIB, "vm.dirty_background_bytes"), 64 * MIB);
        assert_eq!(get(4 * GIB, "vm.dirty_bytes"), 512 * MIB);
        assert_eq!(get(64 * GIB, "vm.dirty_background_bytes"), 256 * MIB);
        assert_eq!(get(64 * GIB, "vm.dirty_bytes"), 2 * GIB);
        assert_eq!(get(128 * GIB, "vm.dirty_background_bytes"), 512 * MIB);
        assert_eq!(get(128 * GIB, "vm.dirty_bytes"), 4 * GIB);
        assert_eq!(get(1024 * GIB, "vm.dirty_bytes"), 4 * GIB, "bounded");
        // above the twelve disks' write queues
        assert!(get(64 * GIB, "vm.dirty_bytes") > 12 * 64 * MIB);
    }

    #[test]
    fn the_free_page_floor_is_the_one_the_budget_reserves() {
        for gib in [4, 64, 128] {
            assert_eq!(
                get(gib * GIB, "vm.min_free_kbytes") * 1024,
                min_free_bytes(gib * GIB).get()
            );
        }
        assert_eq!(get(64 * GIB, "vm.min_free_kbytes"), 262_144);
        assert_eq!(get(64 * GIB, "vm.vfs_cache_pressure"), 50);
        assert_eq!(get(64 * GIB, "vm.watermark_scale_factor"), 100);
        assert!(
            !vm_settings(64 * GIB)
                .iter()
                .any(|(k, _)| *k == "vm.swappiness"),
            "no swap to tune"
        );
        assert_eq!(THP_POLICY, "never");
    }
}

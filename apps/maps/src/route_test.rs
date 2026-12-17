use super::*;

#[cfg(unix)]
#[test]
fn the_routing_cache_is_0700_and_its_stamp_0600_under_umask_002() {
    use azul_storage::testing::{mode_bits, under_umask_002};

    under_umask_002(
        module_path!(),
        "the_routing_cache_is_0700_and_its_stamp_0600_under_umask_002",
        |base| {
            let cache = base.join("routing").join("cache");
            mark_used(&cache, 1_700_000_000);
            let stamp = cache.join(USED_STAMP);
            assert_eq!(std::fs::read_to_string(&stamp).unwrap(), "1700000000");
            assert_eq!(mode_bits(&stamp), 0o600, "the stamp");
            assert_eq!(mode_bits(&cache), 0o700, "the cache folder");
            assert_eq!(
                mode_bits(cache.parent().unwrap()),
                0o700,
                "the folder above it"
            );
        },
    );
}

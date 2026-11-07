#![no_main]
//! init's parsers of what the network, the kernel and the disks hand PID 1 (DHCP replies, SNTP
//! answers, /dev/kmsg records, superblock labels, /proc/self/mounts, input events, HTTP answers,
//! node.toml addresses, the firmware's boot entries): no input panics. `parse.rs` is std only and
//! included as it is.
use libfuzzer_sys::fuzz_target;

#[path = "../../crates/azinit/src/init/parse.rs"]
#[allow(dead_code)]
mod parse;

fuzz_target!(|data: &[u8]| {
    let word = |at: usize| {
        data.get(at..at + 8)
            .and_then(|b| <[u8; 8]>::try_from(b).ok())
            .map(u64::from_be_bytes)
            .unwrap_or(0)
    };
    let xid = (word(0) >> 32) as u32;
    if let Some((kind, lease)) = parse::dhcp_reply(data, xid) {
        // an offer or ack names an address a host may have
        if kind == 2 || kind == 5 {
            assert!(parse::unicast_v4(lease.addr));
        }
    }
    for local in [0, 1_790_000_000, i64::MAX, i64::MIN] {
        for step in [parse::Step::Boot, parse::Step::Running] {
            if let Ok(t) = parse::sntp_reply(data, word(24), local, step) {
                assert!(t >= parse::TIME_FLOOR);
            }
        }
    }
    let _ = parse::xfs_label(data);
    let _ = parse::fat_label(data);
    let _ = parse::power_key_pressed(data);
    let _ = parse::http_ok_body(data);
    let _ = parse::efi_boot_current(data);
    let _ = parse::efi_boot_partition(data);
    if let Ok(s) = std::str::from_utf8(data) {
        let _ = parse::kmsg_record(s);
        let _ = parse::s3d_level(s);
        let _ = parse::static_addr(s);
        let _ = parse::mounts_lists(s, "/run", Some("tmpfs"));
        let _ = parse::mount_source(s, "/boot/esp");
        for d in parse::data_mounts(s) {
            assert!(parse::valid_data_label(d.trim_start_matches("/data/")));
        }
    }
});

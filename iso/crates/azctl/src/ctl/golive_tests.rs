//! The go-live steps' own parts: the servers a config disk can be made for and which of them
//! wait, the config disk written from a server's node.toml, what a challenge zone and a voucher
//! sheet must be.

use azlin_proto::placement::{fixture, Rule};

use super::*;
use crate::ctx::{begin, Io};

/// A run whose configuration lives in `dir`.
fn io_in(dir: &Path) -> Io {
    Io::new(Vec::new(), Vec::new()).with_var("AZLIN_CONFIG_DIR", dir)
}

#[test]
fn every_server_with_a_node_toml_here_is_a_source_and_the_drafts_pending_ones_wait() {
    let dir = tempfile::tempdir().unwrap();
    let (_run, _entered) = begin(io_in(dir.path()));
    for (name, text) in [
        ("s2", "[node]\n[offsite]\nurl = \"x\"\n"),
        ("s1", "[node]\n"),
    ] {
        let d = server_dir("trial", name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("node.toml"), text).unwrap();
    }
    // a folder without a node.toml is no source
    std::fs::create_dir_all(server_dir("trial", "s9")).unwrap();
    let first = fixture::first("eu1", Rule::ONE_SERVER, 1);
    let mut draft = super::super::map::Draft::first(first);
    draft.pending.push(super::super::map::PendingServer {
        id: 2,
        name: "s2".to_string(),
        dc: 0,
        added_at: 1,
    });
    super::super::map::save_draft("trial", &draft).unwrap();
    let doc = boot_doc("trial");
    let names: Vec<&str> = doc.sources.iter().map(|s| s.server.as_str()).collect();
    assert_eq!(names, vec!["s1", "s2"]);
    assert_eq!(doc.waiting, vec!["s2".to_string()]);
    assert!(doc.sources[1].waiting && doc.sources[1].offsite);
    assert!(!doc.sources[0].waiting && !doc.sources[0].offsite);
    // another environment has none of them
    assert!(boot_doc("live").sources.is_empty());
}

#[test]
fn the_config_disk_of_a_server_holds_its_node_toml_and_says_its_size_and_hash() {
    let dir = tempfile::tempdir().unwrap();
    let (_run, _entered) = begin(io_in(dir.path()));
    let d = server_dir("trial", "s2");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("node.toml"), "[node]\nname = \"s2\"\n").unwrap();
    let dest = dir.path().join("azlinesp.img");
    let saved = save_config_disk("trial", "s2", &dest, 1_790_000_000).unwrap();
    assert_eq!(saved.bytes, u64::from(super::super::fatimg::SECTORS) * 512);
    assert_eq!(saved.sha256.len(), 64);
    let img = std::fs::read(&dest).unwrap();
    let toml = b"[node]\nname = \"s2\"\n";
    assert!(img.windows(toml.len()).any(|w| w == toml));
    // a server registered elsewhere has no node.toml here
    assert!(save_config_disk("trial", "s7", &dest, 0).is_err());
}

#[test]
fn a_node_toml_names_the_offsite_copy_by_its_section() {
    assert!(names_offsite("[node]\n[offsite]\nurl = \"https://x\"\n"));
    assert!(names_offsite("  [offsite]  \n"));
    assert!(!names_offsite("[node]\n# [offsite] later\n"));
}

#[test]
fn a_challenge_zone_is_a_dns_name_with_a_dot() {
    assert!(zone_ok("acme.example.net"));
    assert!(zone_ok("acme-zone.example.net."));
    assert!(!zone_ok("localhost"));
    assert!(!zone_ok("bad_zone.example.net"));
    assert!(!zone_ok("-x.example.net"));
    assert!(!zone_ok("a..b"));
    assert!(!zone_ok(""));
}

#[test]
fn a_voucher_sheet_is_months_of_a_tier_or_a_value_and_a_sane_count() {
    let months = VoucherRequest {
        tier: Some("1TB".into()),
        months: 12,
        value_cents: 0,
        count: 10,
    };
    assert!(months.check().is_ok());
    let value = VoucherRequest {
        tier: None,
        months: 0,
        value_cents: 5000,
        count: 1,
    };
    assert!(value.check().is_ok());
    assert!(VoucherRequest {
        months: 12,
        tier: None,
        ..months.clone()
    }
    .check()
    .is_err());
    assert!(VoucherRequest {
        value_cents: 100,
        ..months.clone()
    }
    .check()
    .is_err());
    assert!(VoucherRequest {
        months: 0,
        ..months.clone()
    }
    .check()
    .is_err());
    assert!(VoucherRequest {
        count: 0,
        ..months.clone()
    }
    .check()
    .is_err());
    assert!(VoucherRequest {
        count: MAX_VOUCHERS + 1,
        ..months
    }
    .check()
    .is_err());
}

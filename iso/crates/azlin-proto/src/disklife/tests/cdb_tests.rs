//! The command blocks the node sends a disk, byte for byte as SAT-4, SPC-5 and SBC-4 lay them out.

use crate::disklife::cdb::*;
use crate::disklife::health::TestKind;

#[test]
fn smart_read_data_asks_for_one_512_byte_block_from_the_disk() {
    let c = smart_read_data();
    assert!(c.data_in);
    assert_eq!(
        c.cdb,
        vec![
            0x85,   // ATA PASS-THROUGH (16)
            4 << 1, // protocol: PIO data-in
            // T_DIR (from the disk) | BYT_BLOK (count in blocks) | T_LENGTH 2 (in the sector
            // count field); a count in bytes would ask for one byte
            0x08 | 0x04 | 0x02,
            0,
            0xD0, // features: READ DATA
            0,
            1, // count: one block
            0,
            0, // LBA low
            0,
            0x4F, // LBA mid: SMART's signature
            0,
            0xC2, // LBA high: SMART's signature
            0,
            0xB0, // SMART
            0,
        ]
    );
}

#[test]
fn smart_return_status_moves_no_data_and_asks_for_the_registers_back() {
    let c = smart_return_status();
    assert!(!c.data_in);
    assert_eq!(c.cdb.len(), 16);
    assert_eq!(c.cdb[1], 3 << 1, "protocol: non-data");
    assert_eq!(c.cdb[2], 0x20, "CK_COND, nothing transferred");
    assert_eq!(
        (c.cdb[4], c.cdb[10], c.cdb[12], c.cdb[14]),
        (0xDA, 0x4F, 0xC2, 0xB0)
    );
}

#[test]
fn the_self_test_log_is_read_by_its_address_and_self_tests_start_in_the_background() {
    let c = smart_read_log(SELFTEST_LOG);
    assert!(c.data_in);
    assert_eq!((c.cdb[4], c.cdb[6], c.cdb[8]), (0xD5, 1, 0x06));
    for (kind, sub) in [
        (Some(TestKind::Short), 0x01),
        (Some(TestKind::Long), 0x02),
        (None, 0x7F),
    ] {
        let c = ata_self_test(kind);
        assert!(!c.data_in);
        assert_eq!(
            (c.cdb[4], c.cdb[8], c.cdb[14]),
            (0xD4, sub, 0xB0),
            "{kind:?}"
        );
    }
}

#[test]
fn identify_is_its_own_command_without_the_smart_signature() {
    let c = identify();
    assert!(c.data_in);
    assert_eq!(c.cdb[14], 0xEC);
    assert_eq!((c.cdb[6], c.cdb[10], c.cdb[12]), (1, 0, 0));
}

#[test]
fn log_sense_asks_for_cumulative_values_of_a_page_and_subpage() {
    assert_eq!(
        log_sense(0x15, 0x01).cdb,
        vec![0x4D, 0, 0x40 | 0x15, 0x01, 0, 0, 0, 0x02, 0x00, 0]
    );
    assert!(log_sense(0x03, 0).data_in);
}

#[test]
fn inquiry_asks_for_the_standard_data_or_one_vpd_page() {
    assert_eq!(inquiry(None).cdb, vec![0x12, 0, 0, 0, 96, 0]);
    assert_eq!(inquiry(Some(0xB1)).cdb, vec![0x12, 1, 0xB1, 0, 252, 0]);
}

#[test]
fn the_grown_defect_list_header_is_asked_for_in_bytes_from_index_format() {
    assert_eq!(
        read_grown_defects().cdb,
        vec![0x37, 0, 0x08 | 0x04, 0, 0, 0, 0, 0, 4, 0]
    );
}

#[test]
fn sas_self_tests_start_and_stop_in_the_background() {
    assert_eq!(
        scsi_self_test(Some(TestKind::Short)).cdb,
        vec![0x1D, 1 << 5, 0, 0, 0, 0]
    );
    assert_eq!(
        scsi_self_test(Some(TestKind::Long)).cdb,
        vec![0x1D, 2 << 5, 0, 0, 0, 0]
    );
    assert_eq!(scsi_self_test(None).cdb, vec![0x1D, 4 << 5, 0, 0, 0, 0]);
    assert!(!scsi_self_test(None).data_in);
}

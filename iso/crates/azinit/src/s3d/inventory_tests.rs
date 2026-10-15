//! The node names RAID volumes as such, so the configuration check can tell the operator to
//! switch the controller to HBA mode.

use super::*;

#[test]
fn a_raid_controllers_volume_is_recognised_by_its_model() {
    for m in [
        "PERC H730P Mini",
        "Virtual Disk",
        "LSI MegaRAID SAS",
        "HP LOGICAL VOLUME",
    ] {
        assert!(is_raid_volume(m), "{m}");
    }
    for m in [
        "WDC WUH721816ALE6L4",
        "ST16000NM001G-2KK103",
        "QEMU HARDDISK",
    ] {
        assert!(!is_raid_volume(m), "{m}");
    }
}

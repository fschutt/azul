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

/// A process-mode directory reports itself as a directory, unless a test left it a fake reading
/// that names a disk's identity: then the directory stands in for that disk (a SATA disk of that
/// model, rotation and TRIM), so admission judges it as the disk (the scenario smr-disk-refused).
#[test]
fn a_directory_with_a_fake_disk_identity_stands_in_for_that_disk() {
    use azlin_proto::disklife::health::{DiskHealth, Identity, Protocol};
    use azlin_proto::inventory::SmartSummary;
    let seed = azlin_proto::keys::Seed::generate();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("azlin-data12");
    std::fs::create_dir_all(&dir).unwrap();
    let (plain, told_by) = data_disk(&seed, &dir, "azlin-data12", true).unwrap();
    assert_eq!(
        (plain.transport.as_str(), plain.model.as_str()),
        ("dir", "process-mode directory")
    );
    assert_eq!(told_by, ToldBy::Serial(dir.display().to_string()));
    let fake = DiskHealth {
        dev: "fake".into(),
        at: crate::util::now(),
        protocol: Protocol::Ata,
        smart: SmartSummary {
            readable: true,
            passed: Some(true),
            ..Default::default()
        },
        identity: Some(Identity {
            model: "WDC WD60EFAX-68JH4N1".into(),
            firmware: "82.00A82".into(),
            trim: true,
            rpm: Some(5400),
            zoned: "none".into(),
        }),
        ..Default::default()
    };
    std::fs::write(
        dir.join(crate::s3d::health::FAKE_FILE),
        serde_json::to_vec(&fake).unwrap(),
    )
    .unwrap();
    let (stand_in, _) = data_disk(&seed, &dir, "azlin-data12", true).unwrap();
    assert_eq!(
        (
            stand_in.transport.as_str(),
            stand_in.model.as_str(),
            stand_in.rotational,
            stand_in.trim
        ),
        ("sata", "WDC WD60EFAX-68JH4N1", true, Some(true))
    );
    assert_eq!(stand_in.tag, plain.tag, "the same directory, the same disk");
}

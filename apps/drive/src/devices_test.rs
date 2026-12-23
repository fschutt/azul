use super::DriveDevices;

fn devices() -> DriveDevices {
    let members = ["m_1", "bridge-k7m2p9qx-m_1", "m_2", "bridge-aaaaaaaa-m_2"].map(String::from).to_vec();
    DriveDevices { members, you: Some(String::from("m_1")) }
}

#[test]
fn a_bridge_says_whose_it_is() {
    let _words = crate::l10n::in_english();
    let there = devices();
    assert_eq!(there.words("m_2"), "Device m_2");
    assert_eq!(there.words("bridge-k7m2p9qx-m_1"), "Azlin Bridge of this computer");
    assert_eq!(there.words("bridge-aaaaaaaa-m_2"), "Azlin Bridge of m_2");
    assert_eq!(there.removable(), ["bridge-k7m2p9qx-m_1", "m_2", "bridge-aaaaaaaa-m_2"]);
}

#[test]
fn a_removed_device_takes_its_bridge_off_the_list() {
    let mut there = devices();
    there.removed("m_2");
    assert_eq!(there.members, ["m_1", "bridge-k7m2p9qx-m_1"]);
    there.removed("bridge-k7m2p9qx-m_1");
    assert_eq!(there.members, ["m_1"]);
}

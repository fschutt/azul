use super::{bridge_name, MemberName};

#[test]
fn the_name_of_a_bridge_names_its_device() {
    let name = bridge_name("k7m2p9qx", "m_4f-2a");
    assert_eq!(name, "bridge-k7m2p9qx-m_4f-2a");
    assert_eq!(MemberName::of(&name), MemberName::BridgeOf("m_4f-2a"));
    for device in ["owner", "m_4f", "bridge", "bridge-", "bridge-short-owner", "bridge-k7m2p9qx-", "bridge-k7m2p9qx"] {
        assert_eq!(MemberName::of(device), MemberName::Device, "{device}");
    }
}

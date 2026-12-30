//! What a server does that was started from the ISO.

use azlin_orders::{Digest, PublicKey};
use azlin_proto::iso_start::a_node;

use super::*;
use crate::init::installer::disk::NoStart;

fn node_of(device: &str, mark: Option<&str>) -> OnDisk {
    OnDisk {
        device: device.into(),
        mark: mark.map(str::to_string),
        starts: Err(NoStart::NoRelease),
    }
}

#[test]
fn only_the_boot_menu_of_the_iso_starts_the_installer() {
    let menu = "console=tty0 panic=10 init=/init";
    assert_eq!(of_line(&format!("{menu} {MARK}\n")), StartedFrom::Iso);
    for line in [
        menu.to_string(),
        format!("{menu} azlin.slot=a"),
        // the node that the ISO started from the disk
        format!("{menu} azlin.slot=a {}", iso_start::STILL_THERE),
        format!("{menu} x{MARK}"),
        String::new(),
    ] {
        assert_eq!(of_line(&line), StartedFrom::Disk, "{line}");
    }
}

/// A server that has its node starts it. A server with the node of somebody else, or of the time before, waits for its owner first.
#[test]
fn the_iso_starts_the_node_that_was_set_up_from_it() {
    let (ours, other) = (
        node_of("/dev/sda2", Some("ours")),
        node_of("/dev/sdb2", Some("another")),
    );
    let without = node_of("/dev/sdc2", None);
    let nodes = [other.clone(), without.clone(), ours.clone()];
    assert_eq!(does(Some("ours"), &nodes), Does::Starts(&nodes[2]));
    assert_eq!(
        does(Some("new"), &nodes),
        Does::TakesOrders { or_starts: None }
    );
    for node in [other, without] {
        let nodes = [node];
        assert_eq!(
            does(Some("ours"), &nodes),
            Does::TakesOrders {
                or_starts: Some(&nodes[0])
            }
        );
        // the ISO of the release has no settings, so nobody can give it orders
        assert_eq!(does(None, &nodes), Does::Starts(&nodes[0]));
    }
    assert_eq!(does(None, &nodes), Does::Stays(FromIso::DiskNotStarted));
    assert_eq!(does(None, &[]), Does::Stays(FromIso::NoSettings));
    assert_eq!(
        does(Some("ours"), &[]),
        Does::TakesOrders { or_starts: None }
    );
}

/// The settings are read as AzCtl wrote them. One that cannot be read is no ISO without settings: the server says why it takes no orders.
#[test]
fn the_settings_in_the_iso_name_the_one_computer_that_gives_orders() {
    let folder = tempfile::tempdir().unwrap();
    let read = || Given::read(folder.path());
    let put = |name: &str, bytes: &[u8]| std::fs::write(folder.path().join(name), bytes).unwrap();
    assert!(read().unwrap().is_none());

    let keys = azlin_orders::testing::keys();
    let claim = Claim {
        program: Digest::of(b"the program"),
        name: "Anna, laptop".into(),
        key: PublicKey::of(&keys.verify_keys()),
    };
    let node = a_node('a');
    put(NODE, &node.to_file().unwrap());
    assert!(read().unwrap().is_none(), "an owner is missing");
    put(CLAIM, &claim.to_bytes().unwrap());
    let given = read().unwrap().unwrap();
    assert_eq!(given.node, node);
    assert_eq!(given.owner, Id::of(&keys.verify_keys()));

    for (name, bytes) in [(NODE, &b"{}"[..]), (CLAIM, b"AZCLAIM1"), (CLAIM, b"")] {
        let before = std::fs::read(folder.path().join(name)).unwrap();
        put(name, bytes);
        assert!(read().is_err(), "{name}: {bytes:?}");
        put(name, &before);
    }
}

/// init sees that the program at the door has something to say, and leaves it for the order.
#[test]
fn the_first_byte_is_heard_and_stays_in_the_line() {
    let (mine, mut theirs) = UnixStream::pair().unwrap();
    assert_eq!(heard(&mine), Heard::Nothing);
    theirs.write_all(b"order\n").unwrap();
    assert_eq!(heard(&mine), Heard::Something);
    drop(theirs);
    // the program ended, and what it said is still there
    assert_eq!(heard(&mine), Heard::Something);
    let mut said = String::new();
    (&mine).read_to_string(&mut said).unwrap();
    assert_eq!(said, "order\n");
    assert_eq!(heard(&mine), Heard::Closed);
}

/// An order that has begun is not dropped when its connection is gone: it writes to a disk.
#[test]
fn an_order_outlives_the_program_at_the_door() {
    let guest = |stage| Guest {
        door: None,
        came: Instant::now(),
        stage,
    };
    let (line, _theirs) = UnixStream::pair().unwrap();
    assert!(!guest(Stage::Order(7)).is_gone());
    assert!(guest(Stage::Over).is_gone());
    assert!(guest(Stage::AtTheDoor(line)).is_gone());
}

/// A person would wait in front of this server, and AzCtl never finds it.
#[test]
fn a_server_that_cannot_take_orders_does_not_say_that_it_waits_for_them() {
    assert_eq!(shown(FromIso::WaitsForAzCtl, None), FromIso::TakesNoOrders);
    for other in [FromIso::NoSettings, FromIso::DiskNotStarted] {
        assert_eq!(shown(other, None), other);
    }
}

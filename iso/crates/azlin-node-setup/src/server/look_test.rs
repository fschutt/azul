//! The look at a server: each thing that can stand against an image is found, and what cannot be read is said.

use azlin_proto::image::Channel;

use super::*;
use crate::{
    server::bed::{esp::Esp, image, pack, signed_as, Bed, ADDRESSES, LONG, MIB, ROUTES, ROUTES6},
    Identity, SignedImage,
};

/// A server that everything is right with.
fn good(name: &str) -> (Bed, SignedImage) {
    let bed = Bed::new(name);
    bed.disk("sda", 8, "S1", LONG);
    let image = bed.signed(&pack(&image()));
    (bed, image)
}

fn s1() -> Identity {
    Identity::Serial("S1".into())
}

fn address(text: &str) -> Address {
    Address::try_from(text.to_string()).unwrap()
}

fn mac(text: &str) -> Mac {
    Mac::try_from(text.to_string()).unwrap()
}

#[test]
fn a_good_server_is_shown_as_it_is() {
    let (bed, image) = good("look-good");
    let card = Card {
        mac: mac("96:00:03:a1:b2:c3"),
        name: "eth0".into(),
        cable: Seen::Known(Cable::Connected),
        addresses: Seen::Known(vec![
            Held {
                address: address("203.0.113.7/32"),
                by: GivenBy::Network,
            },
            Held {
                address: address("2001:db8:7::1/64"),
                by: GivenBy::File,
            },
        ]),
        routers: Seen::Known(vec![
            "172.31.1.1".parse().unwrap(),
            "fe80::1".parse().unwrap(),
        ]),
    };
    let server = Server {
        start: Seen::Known("691535fe-b8e1-4267-a3d3-4f5b1e62461e".into()),
        firmware: Seen::Known(Firmware::Uefi(SecureBoot::Off)),
        memory: Seen::Known(3_915_748 * 1024),
        cards: Seen::Known(vec![card]),
        dns: Seen::Known(vec!["9.9.9.9".parse().unwrap()]),
        problems: vec![],
    };
    assert_eq!(bed.look(image), server);
}

/// The problems of a server after one change.
fn after(name: &str, change: impl FnOnce(&Bed)) -> Vec<Problem> {
    let (bed, image) = good(&format!("look-{name}"));
    change(&bed);
    bed.look(image).problems
}

#[test]
fn each_thing_that_is_wrong_is_found() {
    assert_eq!(after("secure", |bed| bed.switch(1)), [Problem::SecureBoot]);
    assert_eq!(
        after("memory", |bed| bed
            .write("proc/meminfo", "MemTotal: 1000 kB")),
        [Problem::Memory { bytes: 1_024_000 }]
    );
    let long = Unfit::LongSectors { bytes: 4096 };
    assert_eq!(
        after("sectors", |bed| bed
            .write("sys/block/sda/queue/logical_block_size", "4096")),
        [
            Problem::NoDisk,
            Problem::Disk {
                disk: s1(),
                why: long
            }
        ]
    );
    let driver = || "vmw_pvscsi".to_string();
    assert_eq!(
        after("disk-driver", |bed| bed.driver(8, &driver())),
        [
            Problem::NoDisk,
            Problem::Disk {
                disk: s1(),
                why: Unfit::NoDriver {
                    driver: driver().into()
                }
            }
        ]
    );
    assert_eq!(
        after("card-driver", |bed| bed.driver(3, "vmxnet3")),
        [
            Problem::NoCard,
            Problem::Card {
                mac: mac("96:00:03:a1:b2:c3"),
                driver: "vmxnet3".into()
            }
        ]
    );
    assert_eq!(
        after("system", |bed| bed
            .mounts(&["8:0 / / rw - ext4 /dev/sda rw"])),
        [Problem::OnlyRunningSystem]
    );
    assert_eq!(
        after("zfs", |bed| {
            bed.kernel.busy.borrow_mut().insert("sda".into());
        }),
        [Problem::OnlyRunningSystem],
        "nobody names what uses it, and no order ends it"
    );
    assert_eq!(
        after("address", |bed| *bed.kernel.ip.borrow_mut() =
            Some([const { String::new() }; 3])),
        [Problem::NoAddress]
    );
    assert_eq!(
        after("room", |bed| {
            bed.disk("sdb", 9, "S2", 20 * MIB);
            bed.put("sdb", 0, &Esp::new().0);
        }),
        [
            Problem::NoRoomForData {
                disk: Identity::Serial("S2".into())
            },
            Problem::OtherSystem {
                disk: Identity::Serial("S2".into())
            },
        ]
    );
    assert_eq!(
        after("bad-disk", |bed| {
            bed.disk("sdb", 9, "S2", 20 * MIB);
            bed.write("sys/block/sdb/size", "many");
        }),
        [Problem::DiskNotRead { name: "sdb".into() }]
    );
}

/// The address then belongs to the bridge.
#[test]
fn a_card_in_a_bridge_has_the_addresses_of_the_bridge() {
    let (bed, image) = good("look-bridge");
    let is_in = |card: &str, over: &str| {
        let folder = bed.at("sys/class/net").join(card);
        fs::create_dir_all(&folder).unwrap();
        std::os::unix::fs::symlink(format!("../{over}"), folder.join("master")).unwrap();
    };
    // the cards that work together are in the bridge
    is_in("eth0", "bond0");
    is_in("bond0", "br0");
    *bed.kernel.ip.borrow_mut() =
        Some([ADDRESSES, ROUTES, ROUTES6].map(|printed| printed.replace("eth0", "br0")));
    let server = bed.look(image);
    assert_eq!(server.problems, []);
    let Seen::Known(cards) = server.cards else {
        panic!()
    };
    let counts = |card: &Card| match (&card.addresses, &card.routers) {
        (Seen::Known(addresses), Seen::Known(routers)) => (addresses.len(), routers.len()),
        (_, _) => (0, 0),
    };
    assert_eq!(cards.iter().map(counts).collect::<Vec<_>>(), [(2, 2)]);
}

#[test]
fn servers_for_names_that_cannot_be_read_are_not_none() {
    let (bed, image) = good("look-names");
    fs::remove_file(bed.at("etc/resolv.conf")).unwrap();
    assert_eq!(bed.look(image.clone()).dns, Seen::Known(vec![]));
    // a file that is there and does not open: here it is a folder
    fs::create_dir(bed.at("etc/resolv.conf")).unwrap();
    assert_eq!(bed.look(image).dns, Seen::NotKnown);
}

/// Two cards, and the image drives one of them: the server works, and the person knows which cable to use.
#[test]
fn one_card_without_a_driver_does_not_stop_the_image() {
    let other = "96:00:03:a1:b2:c4";
    assert_eq!(
        after("two-cards", |bed| bed.card("eth1", 4, other, "igc")),
        [Problem::Card {
            mac: mac(other),
            driver: "igc".into()
        }]
    );
}

/// Silence would be taken for a yes.
#[test]
fn what_cannot_be_read_is_said() {
    let gone = |path: &'static str| move |bed: &Bed| fs::remove_file(bed.at(path)).unwrap();
    let not = |part| [Problem::NotKnown(part)];
    assert_eq!(
        after("no-start", |bed| fs::write(
            bed.at("proc/sys/kernel/random/boot_id"),
            ""
        )
        .unwrap()),
        not(Part::Start)
    );
    assert_eq!(after("no-memory", gone("proc/meminfo")), not(Part::Memory));
    assert_eq!(
        after("no-processor", gone("proc/cpuinfo")),
        not(Part::Processor)
    );
    assert_eq!(
        after("no-switch", |bed| bed.switch(7)),
        not(Part::SecureBoot)
    );
    assert_eq!(
        after("no-switches", |bed| {
            fs::remove_dir_all(bed.at("sys/firmware/efi/efivars")).unwrap();
        }),
        not(Part::SecureBoot),
        "nobody made the switches of the firmware readable"
    );
    assert_eq!(
        after("no-cards", |bed| {
            fs::remove_dir_all(bed.at("sys/class/net")).unwrap();
        }),
        not(Part::Cards)
    );
    assert_eq!(
        after("no-number", |bed| bed
            .write("sys/class/net/eth0/address", "00:00:00:00:00:00")),
        [Problem::NoAddress, Problem::NotKnown(Part::Cards)]
    );
    assert_eq!(
        after("no-ip", |bed| *bed.kernel.ip.borrow_mut() = None),
        not(Part::Addresses)
    );
    assert_eq!(
        after("no-disks", |bed| {
            fs::remove_dir_all(bed.at("sys/block")).unwrap();
        }),
        not(Part::Disks)
    );
}

#[test]
fn a_firmware_without_the_switch_starts_everything() {
    assert_eq!(
        after("switch-gone", |bed| {
            fs::remove_file(bed.at("sys/firmware/efi/efivars").join(SECURE_BOOT)).unwrap();
        }),
        []
    );
    let (bed, image) = good("look-bios");
    fs::remove_dir_all(bed.at("sys/firmware/efi")).unwrap();
    let (firmware, problems) = match Arch::of_this_build().unwrap() {
        Arch::X86 => (Seen::Known(Firmware::Bios), vec![]),
        // no server with this processor starts without it
        Arch::Arm64 => (Seen::NotKnown, vec![Problem::NotKnown(Part::Firmware)]),
    };
    let server = bed.look(image);
    assert_eq!((server.firmware, server.problems), (firmware, problems));
}

#[test]
fn a_bad_image_is_named_together_with_what_the_server_has() {
    let (bed, image) = good("look-image");
    bed.switch(1);
    let changed = SignedImage {
        manifest: image.manifest.replace("v1.2.0", "v1.2.1"),
        ..image
    };
    assert_eq!(
        bed.look(changed).problems,
        [Problem::Image(ImageNo::NotSigned), Problem::SecureBoot]
    );
    bed.switch(0);
    let (arch, packed) = (Arch::of_this_build().unwrap(), pack(&self::image()));
    let level = match arch {
        Arch::X86 => CpuLevel::V3,
        Arch::Arm64 => CpuLevel::V82,
    };
    let newer = signed_as(&bed.key, Channel::Dev, arch, level, &packed);
    assert_eq!(
        bed.look(newer).problems,
        [Problem::Image(ImageNo::OlderProcessor)]
    );
}

/// The controller counts, wherever the disk lies behind it.
#[test]
fn the_drivers_are_those_of_the_controllers() {
    let bed = Bed::new("look-drivers");
    let drivers = |device: &str| {
        let work = bed.owned.work.borrow();
        let machine = Machine {
            system: &*work.system,
            top: &work.top,
            least: work.least,
        };
        match machine.drivers(&bed.at("sys/devices").join(device)) {
            Read::Known(drivers) => drivers.into_iter().collect::<Vec<_>>(),
            Read::NotThere | Read::NotKnown(_) => vec![],
        }
    };
    let link = |to: &str, from: &str| {
        let from = bed.at("sys/devices").join(from);
        fs::create_dir_all(from.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(to, from).unwrap();
    };
    // a disk behind two controllers: the first one is a RAID of the processor, the second one the disk itself
    for (folder, class, driver) in [
        ("slot-20", "0x010400", "vmd"),
        ("slot-20/slot-21", "0x010802", "nvme"),
    ] {
        link("../../bus/pci", &format!("{folder}/subsystem"));
        link(
            &format!("../../drivers/{driver}"),
            &format!("{folder}/driver"),
        );
        bed.write(&format!("sys/devices/{folder}/class"), class);
    }
    fs::create_dir_all(bed.at("sys/devices/slot-20/slot-21/nvme0")).unwrap();
    assert_eq!(drivers("slot-20/slot-21/nvme0"), ["nvme", "vmd"]);
    // one that can have two ways has a link to its controller, and lies somewhere else
    link("../../slot-20/slot-21/nvme0", "virtual/subsystem/nvme0");
    assert_eq!(drivers("virtual/subsystem"), ["nvme", "vmd"]);
    // a disk on USB: the outermost one is the one that all the others need
    link("../../drivers/xhci_hcd", "usb/driver");
    link("../../drivers/usb-storage", "usb/1-1/driver");
    link("../../drivers/pcieport", "driver-of-a-bridge/driver");
    assert_eq!(drivers("usb/1-1"), ["xhci_hcd"]);
    fs::create_dir_all(bed.at("sys/devices/driver-of-a-bridge/thing")).unwrap();
    assert_eq!(drivers("driver-of-a-bridge/thing"), Vec::<String>::new());
    assert_eq!(drivers("not-there"), Vec::<String>::new());
}

#[test]
fn what_ip_prints_is_read_line_by_line() {
    assert_eq!(addresses(ADDRESSES).unwrap().len(), 2);
    let between_two = "3: tun0    inet 10.0.0.1 peer 10.0.0.2/32 scope global tun0";
    assert_eq!(
        addresses(between_two),
        Some(vec![(
            "tun0".into(),
            Held {
                address: address("10.0.0.1/32"),
                by: GivenBy::File
            }
        )])
    );
    assert_eq!(addresses(""), Some(vec![]));
    // a line that says something else than an address is not passed over: the server would look as if it had none
    assert_eq!(
        addresses("2: eth0    inet 203.0.113.700/32 scope global eth0"),
        None
    );

    let router = |card: &str, router: &str| (card.to_string(), router.parse().unwrap());
    assert_eq!(routers(ROUTES), Some(vec![router("eth0", "172.31.1.1")]));
    assert_eq!(routers(ROUTES6), Some(vec![router("eth0", "fe80::1")]));
    let two = "default proto static metric 1024 \\\tnexthop via 192.0.2.1 dev eth0 weight 1 \\\tnexthop via 192.0.2.2 dev eth1 weight 1";
    assert_eq!(
        routers(two),
        Some(vec![
            router("eth0", "192.0.2.1"),
            router("eth1", "192.0.2.2")
        ])
    );
    let other_kind = "default via inet6 fe80::1 dev eth0 proto static";
    assert_eq!(routers(other_kind), Some(vec![router("eth0", "fe80::1")]));
    assert_eq!(routers("default dev tun0 scope link"), Some(vec![]));
    assert_eq!(routers("default via nowhere dev eth0"), None);
}

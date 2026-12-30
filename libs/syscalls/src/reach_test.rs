use super::*;

fn reach() -> Reach {
    Reach {
        places: vec![reads("/run/ring"), reads_if_there("/sys/block"), writes("/data")],
        tcp: Tcp { listens: vec![443], connects: Connects::To(vec![443, 7000]) },
        udp: Udp { listens: vec![7001], sends: Sends::To(vec![53]) },
    }
}

fn ports(plan: &Plan) -> Vec<(u16, u64)> {
    let port = |rule: &Rule| match rule {
        Rule::Port { port, rights } => Some((*port, *rights)),
        Rule::Below { .. } => None,
    };
    plan.rules.iter().filter_map(port).collect()
}

#[test]
fn a_place_gets_what_is_named_and_never_the_right_to_start_a_program() {
    let plan = plan(&reach(), WITH_UDP);
    let of = |wanted: &str| {
        plan.rules.iter().find_map(|rule| match rule {
            Rule::Below { path, rights, missing } if path == Path::new(wanted) => Some((*rights, *missing)),
            Rule::Below { .. } | Rule::Port { .. } => None,
        })
    };
    assert_eq!(of("/run/ring"), Some((0b1100, Missing::IsAFault)));
    assert_eq!(of("/sys/block"), Some((0b1100, Missing::IsPassedOver)));
    let (data, _) = of("/data").unwrap();
    for (closed, bit) in
        [("start a program", 0), ("a device", 6), ("a socket", 9), ("a disk as a device", 11), ("the calls of a device", 15), ("connect to a socket", 16)]
    {
        assert_eq!(data & (1 << bit), 0, "{closed}");
        assert_ne!(plan.files & (1 << bit), 0, "the kernel is told to look at it: {closed}");
    }
}

/// A program that makes a file system gets one disk and one program, and with neither of them the right to change what is in a folder.
#[test]
fn a_program_and_a_device_are_opened_one_by_one() {
    let mut reach = reach();
    reach.places = vec![runs("/sbin/mkfs.xfs"), uses("/dev/sdb")];
    let rights = |version| -> Vec<u64> {
        plan(&reach, version)
            .rules
            .iter()
            .filter_map(|rule| match rule {
                Rule::Below { rights, missing, .. } => {
                    assert_eq!(*missing, Missing::IsAFault);
                    assert_eq!(of_a_file(*rights), *rights, "a file and a device take all of it");
                    Some(*rights)
                }
                Rule::Port { .. } => None,
            })
            .collect()
    };
    assert_eq!(rights(WITH_UDP), [0b101, 1 << 15 | 0b110]);
    // before version 5 the kernel does not look at the calls of a device
    assert_eq!(rights(4), [0b101, 0b110]);
}

#[test]
fn every_right_that_a_version_knows_is_closed_and_none_that_it_does_not() {
    for (version, files, ports, outside) in [
        (1, 0x1FFF, 0, 0),
        (2, 0x3FFF, 0, 0),
        (3, 0x7FFF, 0, 0),
        (4, 0x7FFF, 0b11, 0),
        (5, 0xFFFF, 0b11, 0),
        (6, 0xFFFF, 0b11, 0b11),
        (9, 0x1_FFFF, 0b11, 0b11),
        (10, 0x1_FFFF, 0b1111, 0b11),
        (11, 0x1_FFFF, 0b1111, 0b11),
    ] {
        let plan = plan(&reach(), version);
        assert_eq!((plan.files, plan.ports, plan.outside), (files, ports, outside), "{version}");
        for rule in &plan.rules {
            match rule {
                Rule::Below { rights, .. } => assert!(*rights != 0 && rights & !plan.files == 0, "{version}: {rule:?}"),
                Rule::Port { rights, .. } => assert!(*rights != 0 && rights & !plan.ports == 0, "{version}: {rule:?}"),
            }
        }
    }
}

#[test]
fn a_port_is_open_for_what_it_is_named_for() {
    assert_eq!(ports(&plan(&reach(), WITH_UDP)), [(443, 1), (443, 2), (7000, 2), (7001, 4), (53, 8), (0, 4)]);
    assert_eq!(ports(&plan(&reach(), WITH_UDP - 1)), [(443, 1), (443, 2), (7000, 2)], "this kernel does not look at UDP");
    assert_eq!(ports(&plan(&reach(), 3)), []);
}

/// The ports to send to are not looked at then, and the ports to open still are.
#[test]
fn a_server_for_quic_answers_to_any_port_and_still_opens_only_its_own() {
    let mut reach = reach();
    reach.udp.sends = Sends::ToAnyPort;
    let made = plan(&reach, WITH_UDP);
    assert_eq!(made.ports, 0b0111);
    assert_eq!(ports(&made), [(443, 1), (443, 2), (7000, 2), (7001, 4), (0, 4)]);
}

#[test]
fn a_program_that_names_nothing_reaches_nothing() {
    let nothing =
        Reach { places: vec![], tcp: Tcp { listens: vec![], connects: Connects::To(vec![]) }, udp: Udp { listens: vec![], sends: Sends::To(vec![]) } };
    let plan = plan(&nothing, WITH_UDP);
    assert_eq!(plan.rules, []);
    assert_eq!((plan.files, plan.ports, plan.outside), (0x1_FFFF, 0b1111, 0b11));
}

#[test]
fn a_node_of_a_test_cluster_connects_to_any_port_and_still_opens_only_its_own() {
    let mut reach = reach();
    reach.tcp.connects = Connects::ToAnyPort;
    let made = plan(&reach, WITH_UDP);
    assert_eq!(made.ports, 0b1101);
    assert_eq!(ports(&made), [(443, 1), (7001, 4), (53, 8), (0, 4)]);
}

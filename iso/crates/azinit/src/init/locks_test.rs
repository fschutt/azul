use super::*;
use azlin_syscalls::reach::Files;
use std::path::Path;

fn node(extra: &str) -> NodeToml {
    NodeToml::parse(&format!(
        "node_id = 7\nseed = \"base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\"\ncontrol_token = \"t\"\n{extra}"
    ))
    .unwrap()
}

fn store(extra: &str) -> Reach {
    StoreSettings::of(&node(extra), &[]).reach().unwrap()
}

fn logs(address: &str) -> Reach {
    let settings = LogSettings {
        node_id: 7,
        database: crate::contract::started::LogDatabase::Own {
            address: address.to_string(),
            token: "t".to_string().into(),
        },
        control_roots: vec![],
    };
    settings.reach().unwrap()
}

/// Whether a place of `reach` holds `path`, and what may be done there.
fn may(reach: &Reach, path: &str) -> Option<Files> {
    let of = |wanted: Files| {
        reach
            .places
            .iter()
            .any(|p| p.may == wanted && Path::new(path).starts_with(&p.path))
    };
    if of(Files::Write) {
        Some(Files::Write)
    } else {
        of(Files::Read).then_some(Files::Read)
    }
}

#[test]
fn each_program_reaches_its_own_folders_and_none_of_the_other() {
    let (store, logs) = (store(""), logs("libsql://logs.example.com"));
    for (path, by_the_store, by_the_log_shipper) in [
        ("/data/azlin-data1/meta/raft.db", Some(Files::Write), None),
        ("/run/azlin/next/ready", Some(Files::Write), None),
        ("/run/azlin/health/labels.json", Some(Files::Read), None),
        (files::NET_STATUS, Some(Files::Read), None),
        ("/run/azlin/log/b/1.seg", None, Some(Files::Read)),
        ("/run/azlin/ring/azlin-data1/b", None, Some(Files::Read)),
        (files::SHIPPED, None, Some(Files::Write)),
        // the seed and every password: neither of them
        (files::NODE_TOML, None, None),
        ("/run/azlin/esp/azlin/node.toml", None, None),
        ("/init", None, None),
        ("/proc/1/environ", None, None),
        ("/dev/sda", None, None),
    ] {
        assert_eq!(may(&store, path), by_the_store, "store: {path}");
        assert_eq!(may(&logs, path), by_the_log_shipper, "logs: {path}");
    }
}

/// A node of the local cluster shares the computer with other programs: it writes in its own folder,
/// and the `/tmp` of all and the folder of the node beside it stay closed.
#[test]
fn a_local_node_writes_in_its_own_folder_alone() {
    let reach = local_reach(&node(""), &["/home/ana/dev/n1".into()]);
    for (path, wanted) in [
        ("/home/ana/dev/n1/etilqs_1", Some(Files::Write)),
        ("/home/ana/dev/n2/node.toml", None),
        ("/tmp/a", None),
        ("/var/tmp/a", None),
    ] {
        assert_eq!(may(&reach, path), wanted, "{path}");
    }
    let writes: Vec<_> = reach
        .places
        .iter()
        .filter(|place| place.may == Files::Write)
        .collect();
    assert_eq!(writes.len(), 1, "{writes:?}");
}

/// One line in both lists names no port: the answers of a QUIC server. A second one fails here, and
/// whoever writes it down has to say why.
#[test]
fn only_the_answers_of_the_store_go_to_any_port() {
    let (store, logs) = (store(""), logs("libsql://logs.example.com"));
    assert_eq!(store.udp.sends, Sends::ToAnyPort);
    assert_ne!(store.tcp.connects, Connects::ToAnyPort);
    assert_eq!(logs.udp.sends, Sends::To(vec![53]));
    assert_eq!(logs.tcp.connects, Connects::To(vec![53, 443]));
    assert_eq!((&logs.tcp.listens, &logs.udp.listens), (&vec![], &vec![]));
}

#[test]
fn the_ports_come_from_the_settings() {
    let reach = store(
        "dns = [\"10.0.0.1:5353\"]\n[ports]\ns3 = 443\ncluster = 7000\nadmin = 9100\n[tls]\nenabled = true\nplain_port = 80\n[offsite]\nurl = \"https://dav.example.net:8443/x/\"\n",
    );
    assert_eq!(reach.tcp.listens, [443, 7000, 9100, 80]);
    let Connects::To(connects) = &reach.tcp.connects else {
        panic!("{reach:?}")
    };
    for port in [53, 80, 443, 853, 5353, 7000, 8443] {
        assert!(connects.contains(&port), "{port}: {connects:?}");
    }
    assert!(!connects.contains(&22) && !connects.contains(&9100));
}

/// RED when a store that somebody took over can still call the database or the other provider, although a program beside it does that now.
#[test]
fn the_store_has_no_way_to_those_whom_others_ask() {
    let node = node("[offsite]\nurl = \"https://dav.example.net:8443/x/\"\n");
    let to = |lines: &[LineName]| {
        let settings = StoreSettings::of(&node, &[]).with(lines);
        match settings.reach().unwrap().tcp.connects {
            Connects::To(ports) => ports.contains(&8443),
            Connects::ToAnyPort => true,
        }
    };
    assert!(to(&[]) && to(&[LineName::Rows, LineName::Keys]));
    assert!(!to(&[LineName::Copies]));
}

/// A local VM finds the other nodes at ports of its host. A build for servers passes `[dev]` over.
#[test]
fn a_local_vm_connects_to_the_ports_of_its_peers() {
    let reach = store("[dev]\npeer_ports = [17002, 18002]\n");
    let Connects::To(connects) = &reach.tcp.connects else {
        panic!("{reach:?}")
    };
    for port in [17002, 18002] {
        assert_eq!(
            connects.contains(&port),
            crate::s3d::BUILD.is_dev(),
            "{port}"
        );
    }
    assert!(!connects.contains(&17003));
}

#[test]
fn an_address_with_a_wrong_port_is_an_error_with_its_key() {
    let settings = StoreSettings::of(
        &node("[offsite]\nurl = \"https://dav.example.net:port/\"\n"),
        &[],
    );
    let why = settings.reach().unwrap_err();
    assert!(why.contains("[offsite] url"), "{why}");
}

fn sockets(many: usize) -> Handed {
    let one = || UdpSocket::bind("127.0.0.1:0").unwrap();
    Handed {
        native: std::iter::repeat_with(one).take(many).collect(),
        ..Handed::default()
    }
}

/// The ends come under the names they were sent with: the store must not take the line of the proofs for that of the questions.
#[test]
fn each_line_arrives_under_its_name() {
    let (init, program) = UnixStream::pair().unwrap();
    let mut sent = sockets(SOCKETS_MAX);
    let mut others = Vec::new();
    for name in [
        LineName::Proofs,
        LineName::Copies,
        LineName::Keys,
        LineName::Connections,
        LineName::Rows,
    ] {
        let (ours, theirs) = UnixStream::pair().unwrap();
        (&ours).write_all(name.word().as_bytes()).unwrap();
        others.push(ours);
        sent.lines.put(name, theirs.into());
    }
    send(&init, &sent).unwrap();
    let mut came = receive(&program).unwrap();
    assert_eq!(came.native.len(), SOCKETS_MAX);
    for name in LineName::ALL {
        let end = UnixStream::from(came.lines.take(name).unwrap());
        let mut word = [0u8; 32];
        let long = std::io::Read::read(&mut &end, &mut word).unwrap();
        assert_eq!(&word[..long], name.word().as_bytes());
    }
}

#[test]
fn the_words_of_init_fit_and_are_read_back() {
    assert!(go(SOCKETS_MAX, &LineName::ALL).len() < GO_MAX);
    assert_eq!(go(4, &[LineName::Rows]), "go 4 rows\n");
    assert_eq!(
        names_in(b"go 4 rows proofs\n"),
        [LineName::Rows, LineName::Proofs]
    );
}

/// They have a token and a password, so the ways out are the one server each of them asks, and the resolvers.
#[test]
fn what_asks_for_the_store_connects_to_its_own_server_and_writes_no_file() {
    let node = node(
        "dns = [\"192.0.2.53:5353\"]\n[offsite]\nurl = \"https://dav.example.net:8443/azlin/\"\n",
    );
    let copy = CopySettings::of(&node).unwrap().reach().unwrap();
    let rows = RowsSettings::of(&node).reach().unwrap();
    for reach in [&copy, &rows] {
        assert!(reach.tcp.listens.is_empty() && reach.udp.listens.is_empty());
        assert_eq!(reach.udp.sends, Sends::To(vec![53, 5353]));
        let reads_only = [
            reads("/proc/self"),
            reads("/etc"),
            reads_if_there("/dev/urandom"),
        ];
        assert_eq!(reach.places, reads_only);
    }
    let to = |reach: &Reach, port: u16| match &reach.tcp.connects {
        Connects::To(ports) => ports.contains(&port),
        Connects::ToAnyPort => true,
    };
    assert!(to(&copy, 8443) && !to(&rows, 8443));
    assert!(!to(&copy, node.ports.cluster) && !to(&rows, node.ports.cluster));
}

/// The door has no file and no port of its own, whatever its settings say.
#[test]
fn the_door_reaches_no_file_and_connects_to_nobody() {
    let door = DoorSettings {
        node_id: 7,
        memory: 64 << 20,
    };
    let reach = door.reach().unwrap();
    assert!(reach.places.is_empty(), "{:?}", reach.places);
    assert!(reach.tcp.listens.is_empty() && reach.udp.listens.is_empty());
    assert!(matches!(reach.tcp.connects, Connects::To(ports) if ports.is_empty()));
}

/// It has the seed of the server. RED when it can say it to anybody but the two programs at the other ends of its lines.
#[test]
fn the_program_with_the_keys_has_its_folders_and_no_network() {
    let folders = [
        "/data/azlin-meta/.azlin-keys-3",
        "/data/azlin-data0/.azlin-keys-3",
    ];
    let settings = KeysSettings::of(&node(""), folders.map(Into::into).to_vec());
    let reach = settings.reach().unwrap();
    assert_eq!(reach.places, folders.map(writes));
    assert!(reach.tcp.listens.is_empty() && reach.udp.listens.is_empty());
    assert_eq!(reach.tcp.connects, Connects::To(vec![]));
    assert_eq!(reach.udp.sends, Sends::To(vec![]));
}

#[test]
fn the_sockets_that_init_sends_are_the_ones_that_arrive() {
    for many in [0, 1, 3, SOCKETS_MAX] {
        let (init, program) = UnixStream::pair().unwrap();
        let sent = sockets(many);
        send(&init, &sent).unwrap();
        let ports = |h: &Handed| -> Vec<u16> {
            let port = |s: &UdpSocket| s.local_addr().unwrap().port();
            h.native.iter().map(port).collect()
        };
        assert_eq!(ports(&receive(&program).unwrap()), ports(&sent));
    }
    let (init, _program) = UnixStream::pair().unwrap();
    for more in [1, 2, 3] {
        let why = send(&init, &sockets(SOCKETS_MAX + more)).unwrap_err();
        assert!(why.to_string().contains("at once"), "{more}: {why}");
    }
}

#[test]
fn a_line_that_ends_or_says_something_else_is_an_error() {
    let (init, program) = UnixStream::pair().unwrap();
    drop(init);
    let why = receive(&program).unwrap_err().to_string();
    assert!(why.contains("closed the line"), "{why}");
    let (init, program) = UnixStream::pair().unwrap();
    (&init).write_all(b"go 2\n").unwrap();
    let why = receive(&program).unwrap_err().to_string();
    assert!(why.contains("0 came"), "{why}");
    for said in ["go 0 rows\n", "go 0 nobody\n", "go 0", "go 00\n", "go 0 \n"] {
        let (init, program) = UnixStream::pair().unwrap();
        (&init).write_all(said.as_bytes()).unwrap();
        let why = receive(&program).unwrap_err().to_string();
        assert!(why.contains("came"), "{said}: {why}");
    }
}

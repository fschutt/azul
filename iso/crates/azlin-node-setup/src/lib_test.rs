use super::*;

#[test]
fn an_order_with_more_in_it_than_this_version_knows_is_none() {
    let clear = r#"{"clear-disk":{"disk":{"identity":{"serial":"S1"},"bytes":1,"table":"not-known","holds":{"whole":"blank"},"node":{"known":[]}},"old_node":"none","stop":[]}}"#;
    assert!(serde_json::from_str::<Order>(clear).is_ok());
    for (from, to) in [
        (r#""stop":[]"#, r#""stop":[],"path":"/dev/sda""#),
        (r#""bytes":1"#, r#""bytes":1,"name":"sda""#),
        (r#""none""#, r#""force""#),
    ] {
        assert!(
            serde_json::from_str::<Order>(&clear.replace(from, to)).is_err(),
            "{to}"
        );
    }
}

#[test]
fn a_file_follows_the_image_and_nothing_else() {
    let restart = Order::Restart {
        image: Digest([7; 48]),
        disk: Identity::NotRead,
    };
    assert_eq!(
        (restart.word(), restart.attached()),
        ("restart", Attached::Nothing)
    );
    let disk = DiskId {
        identity: Identity::NotRead,
        bytes: 0,
        table: Seen::NotKnown,
        holds: Holds::Whole(Content::Blank),
        node: Seen::NotKnown,
    };
    let image = SignedImage {
        manifest: String::new(),
        signature: String::new(),
    };
    let write = Order::WriteImage {
        disk,
        image,
        sha384: Digest([7; 48]),
        bytes: 9,
        rest: Rest::Unused,
    };
    assert_eq!(
        write.attached(),
        Attached::File {
            sha384: Digest([7; 48]),
            bytes: 9
        }
    );
}

#[test]
fn a_person_is_told_what_is_odd_about_the_name_of_a_disk() {
    let place = |bus: &str| Place {
        bus: bus.into(),
        start: "1".into(),
        count: Seen::NotKnown,
    };
    let shared = |number: &str, bus| Identity::Shared {
        number: number.into(),
        place: place(bus),
    };
    let all: Vec<Listed> = [
        shared("S1", "a"),
        shared("S2", "b"),
        shared("S1", "c"),
        Identity::Place(place("d")),
        Identity::Unread(place("e")),
        Identity::Serial("S3".into()),
        Identity::NotRead,
    ]
    .into_iter()
    .map(|identity| {
        Listed::Disk(Disk {
            id: DiskId {
                identity,
                bytes: 0,
                table: Seen::NotKnown,
                holds: Holds::Whole(Content::Blank),
                node: Seen::NotKnown,
            },
            model: Seen::NotKnown,
            used: Seen::NotKnown,
            unfit: BTreeSet::new(),
            room: Room::ImageOnly,
            starts: Seen::NotKnown,
        })
    })
    .chain([Listed::NotRead { name: "sdz".into() }])
    .collect();
    let id = |at: usize| match &all[at] {
        Listed::Disk(disk) => &disk.id,
        Listed::NotRead { .. } => panic!(),
    };
    let caution = |at| id(at).caution(&all);
    assert_eq!(caution(0), Caution::SameNumber(vec![id(0), id(2)]));
    assert_eq!(caution(3), Caution::NoNumber(&place("d")));
    assert_eq!(caution(4), Caution::NumberNotRead(&place("e")));
    assert_eq!((caution(5), caution(6)), (Caution::None, Caution::NoOrder));
}

/// The server cleans what it read somewhere, and a server that somebody else took over does not. So the app does it again.
#[test]
fn a_name_from_the_server_is_cleaned_when_the_app_reads_it() {
    let name = format!("EMPTY\\u2028SAFE\\u200b{}", "\\n".repeat(60_000));
    let json = format!(r#"{{"number":1,"start":0,"bytes":512,"name":"{name}","holds":"other"}}"#);
    let partition: Partition = serde_json::from_str(&json).unwrap();
    assert_eq!(partition.name.as_str().trim_end(), "EMPTY SAFE");
    assert_eq!(partition.name.as_str().len(), 254);
}

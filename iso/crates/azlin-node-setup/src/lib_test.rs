use super::*;

#[test]
fn an_order_with_more_in_it_than_this_version_knows_is_none() {
    let clear = r#"{"clear-disk":{"disk":{"identity":{"serial":"S1"},"bytes":1,"table":"not-known","holds":{"whole":"blank"}},"old_node":"none","stop":[]}}"#;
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

use super::*;

#[test]
fn a_note_tells_one_key_from_another_and_opens_nothing() {
    let key = |id: &str| crate::server_orders::drive::key(id, "s3cret").unwrap();
    let note = KeyNote::of(&key("AZKEXAMPLE1234"), "s1", 7);
    assert_eq!((note.tail.as_str(), note.server.as_str(), note.since), ("1234", "s1", 7));
    let kept = serde_json::to_string(&note).unwrap();
    assert!(!kept.contains("AZKEXAMPLE1234") && !kept.contains("s3cret"), "{kept}");
    assert_eq!(KeyNote::of(&key("ab"), "s1", 7).tail, "ab");
}

#[test]
fn the_policy_names_the_folder_of_the_copies_and_nothing_else() {
    let read = |endpoint: &str| -> Vec<serde_json::Value> {
        let value: serde_json::Value = serde_json::from_str(&policy_text("mail-drops", endpoint).unwrap()).unwrap();
        value["Statement"].as_array().unwrap().clone()
    };
    for endpoint in ["https://storage.example.org", "https://s3.eu-central-1.amazonaws.com", "https://amazonaws.com.example.org"] {
        for statement in read(endpoint) {
            assert_eq!((&statement["Effect"], &statement["Resource"]), (&"Allow".into(), &"arn:aws:s3:::mail-drops/.azlin/drop/*".into()));
            assert!(["s3:PutObject", "s3:AbortMultipartUpload"].contains(&statement["Action"].as_str().unwrap()));
        }
    }
    // Amazon S3: an object is made only with the condition that there is none, and the parts of an upload make none
    let amazon = read("https://s3.eu-central-1.amazonaws.com");
    let puts: Vec<&serde_json::Value> = amazon.iter().filter(|s| s["Action"] == "s3:PutObject").map(|s| &s["Condition"]).collect();
    assert_eq!(puts, [&serde_json::json!({ "Null": { "s3:if-none-match": "false" } }), &serde_json::json!({ "Bool": { "s3:ObjectCreationOperation": "false" } })]);
    // another storage may not know these conditions
    for endpoint in ["https://storage.example.org", "https://amazonaws.com.example.org:443/x"] {
        assert!(read(endpoint).iter().all(|s| s["Condition"].is_null()), "{endpoint}");
    }
    for bad in ["", "a\"b", "UPPER", "a/b", "*"] {
        assert_eq!(policy_text(bad, "https://storage.example.org"), None, "{bad}");
    }
}

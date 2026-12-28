use super::*;
use crate::scratch::Scratch;

const NOW: u64 = 1_800_000_000_000;

fn owner() -> Owner {
    Owner::generate().unwrap()
}

fn order() -> Order {
    Order { net: "net".to_string(), to: "me".to_string(), run: "run-1".to_string(), issued_ms: NOW }
}

fn open(envelope: &Value, owner: &Owner, last: u64, now: u64) -> Result<Order, String> {
    Order::open(envelope, &owner.verify, "net", "me", last, now)
}

#[test]
fn an_order_counts_for_its_machine_at_its_time_and_once() {
    let owner = owner();
    let signed = order().sign(&owner).unwrap();
    assert_eq!(open(&signed, &owner, 0, NOW + 1000).unwrap(), order());
    assert!(open(&signed, &owner, NOW, NOW + 1000).unwrap_err().contains("already"));
    assert!(open(&signed, &owner, NOW + 5, NOW + 1000).unwrap_err().contains("already"));
    assert!(open(&signed, &owner, 0, NOW + VALID_MS + 1).unwrap_err().contains("this moment"));
    assert!(open(&signed, &owner, 0, NOW - SKEW_MS - 1).unwrap_err().contains("this moment"));
    for other in [Order { net: "other".to_string(), ..order() }, Order { to: "other".to_string(), ..order() }] {
        assert!(open(&other.sign(&owner).unwrap(), &owner, 0, NOW).unwrap_err().contains("another machine"));
    }
    assert!(open(&Order { run: "$(id)".to_string(), ..order() }.sign(&owner).unwrap(), &owner, 0, NOW).unwrap_err().contains("name"));
}

#[test]
fn an_order_of_another_key_or_with_changed_words_or_of_another_kind_is_refused() {
    let (owner, stranger) = (owner(), self::owner());
    assert!(open(&order().sign(&stranger).unwrap(), &owner, 0, NOW).is_err());
    let mut signed = order().sign(&owner).unwrap();
    signed["body"] = hex(br#"{"v":1,"net":"net","to":"me","run":"run-2","issued_ms":1800000000000}"#).into();
    assert!(open(&signed, &owner, 0, NOW).is_err());
    // the same bytes, signed as something else
    let body = serde_json::to_vec(&json!({"v": 1, "net": "net", "to": "me", "run": "run-1", "issued_ms": NOW})).unwrap();
    let other = json!({"v": 1, "body": hex(&body), "sig": hex(&owner.sign(keys::DOMAIN_RELEASE, &body).unwrap())});
    assert!(open(&other, &owner, 0, NOW).is_err());
}

#[test]
fn an_order_that_was_taken_is_not_taken_again_and_a_damaged_note_of_it_lets_none_in() {
    let dir = Scratch::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-update-order-{}", std::process::id())));
    std::fs::create_dir_all(&*dir).unwrap();
    let home = Home::at(dir.to_path_buf());
    let owner = owner();
    let signed = order().sign(&owner).unwrap();
    let take = |envelope: &Value| take(&home, envelope, &owner.verify, "net", "me", NOW);
    assert!(take(&json!({"v": 1})).is_err());
    assert_eq!(take(&signed).unwrap().run, "run-1");
    assert!(take(&signed).unwrap_err().contains("already"));
    assert!(take(&Order { issued_ms: NOW + 1, ..order() }.sign(&owner).unwrap()).is_ok());
    std::fs::write(home.dir.join(LAST), "x").unwrap();
    assert!(take(&Order { issued_ms: NOW + 2, ..order() }.sign(&owner).unwrap()).unwrap_err().contains("something else"));
}

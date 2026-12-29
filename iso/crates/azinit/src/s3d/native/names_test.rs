use super::*;

fn account(byte: u8) -> AccountId {
    AccountId::from_bytes([byte; 16])
}

fn space(byte: u8) -> SpaceId {
    SpaceId::from_bytes([byte; 16])
}

fn pack(byte: u8) -> ObjectName {
    ObjectName::Pack {
        id: PackId::from_bytes([byte; 16]),
    }
}

fn repository(name: &str) -> ObjectName {
    ObjectName::Repository {
        name: RepositoryName::parse(name).unwrap(),
    }
}

fn drop(request: u8, drop: u8) -> ObjectName {
    ObjectName::Drop {
        request: RequestId::from_bytes([request; 16]),
        drop: DropId::from_bytes([drop; 16]),
    }
}

/// The keys as they stand in the plan. RED when somebody changes one: every object that a server has
/// would be at another place than the one where it is looked for.
#[test]
fn the_places_are_those_of_the_plan() {
    let (account, space) = (account(0xAC), space(0x5A));
    let a = "ac".repeat(16);
    let s = "5a".repeat(16);
    let place = Place::object(&account, &space, &pack(0xB7));
    assert_eq!(place.bucket().as_str(), a);
    assert_eq!(place.key(), format!("s/{s}/p/b7/{}", "b7".repeat(16)));
    let place = Place::object(&account, &space, &repository("log/00a7-3f9c"));
    assert_eq!(place.bucket().as_str(), a);
    assert_eq!(place.key(), format!("s/{s}/.azlin/meta/log/00a7-3f9c"));
    let place = Place::object(&account, &space, &drop(0xD1, 0xD2));
    assert_eq!(place.bucket().as_str(), a);
    let (request, dropped) = ("d1".repeat(16), "d2".repeat(16));
    assert_eq!(
        place.key(),
        format!("s/{s}/.azlin/drop/{request}/{dropped}")
    );
    let place = Place::head(&account, &space);
    assert_eq!(place.bucket().as_str(), a);
    assert_eq!(place.key(), format!("s/{s}/.azlin/head"));
}

/// Nobody can name the head, or an object of another space, as an object. RED when the head lies under
/// `meta/`: then `pack_commit` with the name `head` replaces it, and nobody compares anything.
#[test]
fn no_name_leads_out_of_its_shelf() {
    let (account, space) = (account(1), space(2));
    let head = Place::head(&account, &space);
    for text in [
        "head",
        "../head",
        "x/../../head",
        "/head",
        ".azlin/head",
        "a//head",
        "head/",
        "%2e%2e/head",
    ] {
        let Ok(name) = RepositoryName::parse(text) else {
            continue;
        };
        let place = Place::object(&account, &space, &ObjectName::Repository { name });
        assert_ne!(place, head, "`{text}` leads to the head");
        let shelf = Shelf::of(&account, &space, ObjectClass::Repository);
        assert!(place.key().starts_with(shelf.prefix()), "`{text}`");
    }
}

/// From a key back to the name, and only when the key is the one that this name has.
#[test]
fn a_key_leads_back_to_its_name() {
    let (account, space) = (account(1), space(2));
    for (class, name) in [
        (ObjectClass::Pack, pack(0xB7)),
        (ObjectClass::Repository, repository("log/1-a")),
        (ObjectClass::Repository, repository("checkpoint.3")),
        (ObjectClass::Drop, drop(0xD1, 0xD2)),
    ] {
        let shelf = Shelf::of(&account, &space, class);
        let key = shelf.key(&name);
        assert_eq!(shelf.name(&key), Some(name.clone()));
        assert_eq!(key, Place::object(&account, &space, &name).key());
        // the same key on the shelf of another space
        let other = Shelf::of(&account, &SpaceId::from_bytes([3; 16]), class);
        assert_eq!(other.name(&key), None);
    }
    let packs = Shelf::of(&account, &space, ObjectClass::Pack);
    let id = "b7".repeat(16);
    for foreign in [
        format!("{}00/{id}", packs.prefix()),
        format!("{}b7/{}", packs.prefix(), id.to_uppercase()),
        format!("{}b7/{id}/x", packs.prefix()),
        format!("{}b7", packs.prefix()),
        packs.prefix().to_string(),
    ] {
        assert_eq!(packs.name(&foreign), None, "{foreign}");
    }
    let parts = Shelf::of(&account, &space, ObjectClass::Repository);
    for foreign in ["Log/1", "a//b", "", "../head"] {
        assert_eq!(parts.name(&format!("{}{foreign}", parts.prefix())), None);
    }
}

/// The leader of the metadata group has only the bucket and the key, and gives the entries and heads of an account
/// more room than its files. RED when it takes something for an entry that is none: then it is a file with that room.
#[test]
fn a_key_says_what_lies_there() {
    let (account, space) = (account(0xAC), space(0x5A));
    let bucket = account.to_string();
    let head = Place::head(&account, &space);
    let lies = what_lies_at(&bucket, head.key()).unwrap();
    assert_eq!((lies.writes(), lies), (Writes::Index, Lies::Head));
    for (name, writes) in [
        (pack(0xB7), Writes::Files),
        (repository("log/00a7-3f9c"), Writes::Index),
        (repository("head"), Writes::Index),
        (drop(0xD1, 0xD2), Writes::Files),
    ] {
        let place = Place::object(&account, &space, &name);
        let lies = what_lies_at(&bucket, place.key()).unwrap();
        assert_eq!(lies.writes(), writes, "{name:?}");
        assert_eq!(lies, Lies::Object(name));
    }
    let s = "5a".repeat(16);
    for foreign in [
        format!("s/{s}/.azlin/head/"),
        format!("s/{s}/.azlin/heads"),
        format!("s/{s}/.azlin/meta/"),
        format!("s/{s}/.azlin/meta/../head"),
        format!("s/{}/.azlin/head", s.to_uppercase()),
        format!("s/{s}0/.azlin/head"),
        format!("/s/{s}/.azlin/head"),
        format!("x/s/{s}/.azlin/head"),
        format!("s/{s}/p/00/{}", "b7".repeat(16)),
        "s/.azlin/head".to_string(),
        ".azlin/meta/log/1".to_string(),
        "s/".to_string(),
        String::new(),
    ] {
        assert_eq!(what_lies_at(&bucket, &foreign), None, "{foreign}");
    }
    for other in ["", "d-a", &bucket.to_uppercase(), &bucket[1..]] {
        assert_eq!(what_lies_at(other, head.key()), None, "{other}");
        assert_eq!(Bucket::parse(other), None, "{other}");
    }
    assert_eq!(Bucket::parse(&bucket), Some(Bucket::of(&account)));
}

/// A list goes on after a name, so names and keys have to stand in the same order.
#[test]
fn names_and_keys_have_one_order() {
    let shelf = Shelf::of(&account(1), &space(2), ObjectClass::Pack);
    let mut names: Vec<ObjectName> = (0..=255u8)
        .map(|byte| {
            let mut id = [byte.wrapping_mul(37); 16];
            id[1] = byte;
            ObjectName::Pack {
                id: PackId::from_bytes(id),
            }
        })
        .collect();
    names.sort();
    let keys: Vec<String> = names.iter().map(|name| shelf.key(name)).collect();
    assert!(keys.is_sorted());
    let shelf = Shelf::of(&account(1), &space(2), ObjectClass::Repository);
    let mut names: Vec<ObjectName> = ["a", "a-b", "a/b", "a.b", "a0", "log/10", "log/2"]
        .map(repository)
        .to_vec();
    names.sort();
    let keys: Vec<String> = names.iter().map(|name| shelf.key(name)).collect();
    assert!(keys.is_sorted());
}

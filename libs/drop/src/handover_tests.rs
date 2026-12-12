//! The hand-over files: names, the ack, and the drive's key record.

use crate::{
    entropy::Seeded,
    error::DropError,
    handover::{
        ack_file, err_file, name_of_sealed, new_name, object_key, sealed_file, sha256_hex, to_hex,
        valid_name, Ack, DropPublicRecord, ErrNote, MAX_RECORD_BYTES,
    },
    keys::DropSecret,
};

const NAME: &str = "0123456789abcdef0123456789abcdef";

#[test]
fn only_32_lowercase_hex_digits_are_a_name() {
    assert!(valid_name(NAME));
    let bad_names: Vec<String> = vec![
        String::new(),
        "abc".to_string(),
        NAME[1..].to_string(),
        format!("{NAME}0"),
        NAME.to_uppercase(),
        "../etc/passwd/0123456789abcdef01".to_string(),
        "0123456789abcdef0123456789abcde/".to_string(),
    ];
    for bad in &bad_names {
        assert!(!valid_name(bad), "{bad}");
    }
}

#[test]
fn a_new_name_is_valid_and_a_file_name_gives_its_name_back() {
    let name = new_name(&mut Seeded::new(b"n")).unwrap();
    assert!(valid_name(&name));
    assert_eq!(name_of_sealed(&sealed_file(&name)), Some(name.as_str()));
    assert_eq!(name_of_sealed(&ack_file(&name)), None);
    assert_eq!(name_of_sealed(&err_file(&name)), None);
    assert_eq!(name_of_sealed(".tmp-1.azx"), None);
    assert_eq!(object_key(&name), Ok(format!(".azlin/drop/{name}")));
    assert_eq!(object_key("../x"), Err(DropError::BadName));
}

#[test]
fn sha256_is_the_standard_one() {
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(to_hex(&[0, 15, 16, 255]), "000f10ff");
}

#[test]
fn an_ack_reads_back_and_a_bad_one_is_refused() {
    let ack = Ack {
        object: format!(".azlin/drop/{NAME}"),
        size: 12,
        sha256: sha256_hex(b"x"),
        at: 1_765_300_000,
    };
    assert_eq!(Ack::parse(ack.to_json().as_bytes()), Ok(ack.clone()));
    let wrong_folder = Ack {
        object: format!("mail/Inbox/{NAME}"),
        ..ack.clone()
    };
    assert_eq!(
        Ack::parse(wrong_folder.to_json().as_bytes()),
        Err(DropError::BadRecord("ack-object"))
    );
    let wrong_name = Ack {
        object: ".azlin/drop/../../x".to_string(),
        ..ack.clone()
    };
    assert_eq!(
        Ack::parse(wrong_name.to_json().as_bytes()),
        Err(DropError::BadRecord("ack-object"))
    );
    let wrong_hash = Ack {
        sha256: "ABC".to_string(),
        ..ack
    };
    assert_eq!(
        Ack::parse(wrong_hash.to_json().as_bytes()),
        Err(DropError::BadRecord("ack-hash"))
    );
    assert_eq!(Ack::parse(b"{"), Err(DropError::BadRecord("ack-json")));
    assert_eq!(
        Ack::parse(&vec![b' '; MAX_RECORD_BYTES + 1]),
        Err(DropError::BadRecord("ack-size"))
    );
}

#[test]
fn a_note_reads_back() {
    let note = ErrNote {
        code: "storage-down".to_string(),
        at: 5,
        tries: 3,
    };
    assert_eq!(ErrNote::parse(note.to_json().as_bytes()), Ok(note));
    assert_eq!(ErrNote::parse(b"[]"), Err(DropError::BadRecord("err-json")));
}

#[test]
fn the_key_record_gives_the_key_and_checks_its_id() {
    let (_, public) = DropSecret::generate(&mut Seeded::new(b"rec-1")).unwrap();
    let record = DropPublicRecord::of(&public);
    assert_eq!(record.suite, 5);
    assert_eq!(record.key_id.len(), 32);
    assert_eq!(record.to_public(), Ok(public.clone()));
    let json = serde_json::to_string(&record).unwrap();
    assert_eq!(
        serde_json::from_str::<DropPublicRecord>(&json).unwrap(),
        record
    );

    let wrong_id = DropPublicRecord {
        key_id: "0".repeat(32),
        ..record.clone()
    };
    assert_eq!(
        wrong_id.to_public(),
        Err(DropError::BadRecord("drop.key_id"))
    );
    let unknown = DropPublicRecord {
        suite: 3,
        ..record.clone()
    };
    assert_eq!(unknown.to_public(), Err(DropError::UnknownSuite(3)));
    let not_base64 = DropPublicRecord {
        public: "!!".to_string(),
        ..record.clone()
    };
    assert_eq!(
        not_base64.to_public(),
        Err(DropError::BadRecord("drop.public"))
    );
    let short = DropPublicRecord {
        public: "AAAA".to_string(),
        ..record
    };
    assert_eq!(short.to_public(), Err(DropError::BadPublicKey));
}

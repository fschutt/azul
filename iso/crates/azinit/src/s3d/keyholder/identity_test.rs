//! A new identity key while the operator has not signed it yet.

use azlin_proto::keys::Seed;
use azlin_regbase::{KeyEpoch, LeaderTime, MetaGroupId};
use azlin_registry::rows::{KeyEpochRow, KeyState};
use azlin_registry::{Change, MemRegistry, RegistryStore};

use super::*;

fn rows_with(public: &SignerPublic) -> KeyRows {
    let mut reg = MemRegistry::default();
    let row = KeyEpochRow {
        group: MetaGroupId::FIRST,
        kind: KeyKind::Identity,
        epoch: KeyEpoch::new(1),
        public: public.clone(),
        cert: None,
        not_before: LeaderTime::from_secs(1),
        not_after: LeaderTime::from_secs(2),
        state: KeyState::Active,
        failure: None,
        sealed: Vec::new(),
    };
    reg.commit(&[Change::PutKeyEpoch(row)]).unwrap();
    KeyRows::read(&reg, MetaGroupId::FIRST).unwrap()
}

/// The operator signs the map a day later, and the server was updated in between.
#[test]
fn the_key_is_the_same_one_after_a_restart_and_goes_when_it_is_in_the_registry() {
    let home = tempfile::tempdir().unwrap();
    let key = Seed::generate().box_key();
    let shown = Waiting::open(home.path(), &key, 1).public().unwrap();
    let waiting = Waiting::open(home.path(), &key, 1);
    assert_eq!(waiting.public().unwrap(), shown);
    let secret = waiting.key().unwrap().unwrap();
    assert_eq!(*secret.public(), shown);
    let file = std::fs::read(home.path().join(FILE)).unwrap();
    let secret = secret.secret();
    let seeds = secret.get(2..34).unwrap();
    assert!(
        !file.windows(seeds.len()).any(|part| part == seeds),
        "the secret half lies on the disk as it is"
    );
    let another = Waiting::open(tempfile::tempdir().unwrap().path(), &key, 1);
    waiting.is_in(&rows_with(&another.public().unwrap()));
    assert!(home.path().join(FILE).exists(), "that is another key");
    waiting.is_in(&rows_with(&shown));
    assert!(!home.path().join(FILE).exists());
    assert!(waiting.key().unwrap().is_none());
    assert_ne!(
        waiting.public().unwrap(),
        shown,
        "the next one is a new one"
    );
}

/// The operator compares the code that this server says with the one that AzCtl shows, and AzCtl makes it from the key as a map has it.
#[test]
fn a_key_has_the_same_code_here_and_in_a_map() {
    use azlin_proto::placement::sign::PublicKeys;
    let home = tempfile::tempdir().unwrap();
    let key = Seed::generate().box_key();
    let shown = Waiting::open(home.path(), &key, 1).public().unwrap();
    let in_the_map = PublicKeys::from_bytes(shown.keys()).unwrap();
    assert_eq!(code(&shown), fingerprint(&in_the_map.signer_id()));
    let groups: Vec<usize> = code(&shown).split('-').map(str::len).collect();
    assert_eq!(groups, [4; 5]);
}

/// Another server gets the file, or this one gets a new seed: the key does not open, and a new one takes its place.
#[test]
fn the_file_opens_on_the_server_that_made_it_only() {
    let home = tempfile::tempdir().unwrap();
    let key = Seed::generate().box_key();
    let shown = Waiting::open(home.path(), &key, 1).public().unwrap();
    for (key, me) in [(Seed::generate().box_key(), 1), (key, 2)] {
        assert!(Waiting::open(home.path(), &key, me).key().is_err());
    }
    let new = Waiting::open(home.path(), &Seed::generate().box_key(), 1);
    assert_ne!(new.public().unwrap(), shown);
}

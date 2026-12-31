//! The store and the program with the keys, when that one is another process: what comes back over the line, and what the store does while the
//! program is away.

use azlin_creds::Credential;
use azlin_mesh::proof::{Claim, Part, EXPORTER_BYTES};
use azlin_mesh::{Id, Keys as _};
use azlin_proto::keys::{seal_to_b64, Seed};
use azlin_regbase::KeyEpoch;

use super::super::apart::Apart;
use super::super::bed::{at, facts, Bed, GROUP};
use super::*;
use crate::s3d::meta::registry::issue::{NotSigned, Signs as _};
use crate::s3d::meta::registry::SqlRegistry;

/// A group whose keys were made by a program of its own.
async fn founded() -> (Bed, Apart) {
    let mut bed = Bed::new();
    let program = bed.part();
    bed.name_the_identity().await;
    assert_eq!(bed.lead(at(0)).await, Vec::<String>::new());
    (bed, program)
}

/// From the first identity key to a signed credential. RED when a value does not come back from the line as it went in.
#[tokio::test]
async fn the_keys_of_a_group_are_made_and_used_over_the_line() {
    let (bed, program) = founded().await;
    let key = bed.keys.open().await.unwrap();
    let asked = facts(1, at(60));
    let paper = bed.keys.credential(key, asked.clone()).await.unwrap();
    let paper = Credential::decode(&paper).unwrap();
    assert_eq!(paper.certificate().cred_pub.id(), key);
    assert_eq!(paper.claims().account, asked.account);
    let heard = program.heard();
    for question in [
        "IdentityToName",
        "TakeMap",
        "Raise",
        "AskNumbers",
        "TakeStep",
        "OpenKey",
        "SignCredential",
    ] {
        assert!(heard.contains(&question), "{question}: {heard:?}");
    }
}

/// init starts the program anew while clients come in. RED when they are refused until the leader makes another key.
#[tokio::test]
async fn a_program_that_starts_anew_goes_on_where_it_was() {
    let (bed, program) = founded().await;
    let key = bed.keys.open().await.unwrap();
    program.starts(bed.program());
    program.heard();
    bed.keys.credential(key, facts(1, at(60))).await.unwrap();
    // it has its numbers and its map from its own folder
    assert_eq!(
        program.heard(),
        [
            "SignCredential",
            "OpenKey",
            "Begin",
            "OpenKey",
            "SignCredential"
        ]
    );
}

/// The folder of the program is empty after a start. RED when it takes this server for a new one: then a database of last week brings a key back
/// that the operator has ended.
#[tokio::test]
async fn a_program_that_lost_its_numbers_opens_no_key() {
    let (bed, program) = founded().await;
    let key = bed.keys.open().await.unwrap();
    program.ends();
    std::fs::remove_dir_all(bed.dir.path().join("keys")).unwrap();
    program.starts(bed.program());
    let paper = bed.keys.credential(key, facts(1, at(60))).await;
    assert!(matches!(paper, Err(NotSigned::Fault(_))), "{paper:?}");
}

#[tokio::test]
async fn an_answer_that_breaks_off_is_asked_for_again() {
    let (bed, program) = founded().await;
    let key = bed.keys.open().await.unwrap();
    program.heard();
    program.breaks_off(3);
    bed.keys.credential(key, facts(1, at(60))).await.unwrap();
    assert_eq!(program.heard(), ["SignCredential"; 4]);
}

/// The reason goes to the log, so it names the question and leaves out what was asked.
#[test]
fn a_program_that_is_away_is_an_answer_too() {
    let asked = OpenToken {
        sealed: "a sealed row".into(),
    };
    let until = Instant::now() + Duration::from_millis(200);
    let why = far::ask(&Apart::default(), asked, until).unwrap_err();
    let why = why.to_string();
    assert!(why.contains("OpenToken"), "{why}");
    assert!(!why.contains("a sealed row"), "{why}");
}

/// The store looks for the keys of its blocks at every poll. RED when it loses its blocks for the moment in which init starts the program anew.
#[test]
fn a_block_key_that_was_opened_stays_open() {
    let mut bed = Bed::new();
    let program = bed.part();
    let (way, block) = (bed.keys.way().clone(), BoxKey::generate());
    let sealed = seal_to_b64(&way.public(), &block.secret()).unwrap();
    let opened = || way.block_key(&sealed).unwrap().public_b64();
    program.heard();
    assert_eq!(opened(), block.public_b64());
    program.ends();
    assert_eq!(opened(), block.public_b64());
    assert_eq!(program.heard(), ["OpenBlockKey"]);
}

/// Most entries of the log change no key.
#[tokio::test]
async fn the_numbers_rise_once_for_the_same_rows() {
    let (mut bed, program) = founded().await;
    program.heard();
    let rows = KeyRows::read(&SqlRegistry::new(&bed.db), GROUP).unwrap();
    bed.remembers.remember(&rows).unwrap();
    assert_eq!(program.heard(), Vec::<&str>::new());
    bed.revoke(KeyEpoch::new(1), at(60));
    assert_eq!(program.heard(), ["Raise"]);
}

/// The store proves itself to the other servers of its own network. The proof for a client is the one that a stranger would want most, and
/// the door asks for it on a line of its own.
#[test]
fn the_store_gets_proofs_for_servers_alone() {
    let mut bed = Bed::new();
    let program = bed.part();
    let links = bed.keys.way().links();
    assert_eq!(links.public(), bed.seed.mesh_keys().verify_keys());
    let other = Id::of(&Seed::generate().mesh_keys().verify_keys());
    let exporter = [7; EXPORTER_BYTES];
    let prove = |part, kind, network| {
        links.prove(&Wanted {
            part,
            kind,
            network,
            other: &other,
            exporter: &exporter,
        })
    };
    let storage = NetworkKind::Storage;
    for (part, another) in [
        (Part::Caller, Part::Answerer),
        (Part::Answerer, Part::Caller),
    ] {
        let proof = prove(part, storage, NETWORK).unwrap();
        let claim = Claim::read(&proof).unwrap();
        assert_eq!(claim.check(part, storage, &other, &exporter), Ok(()));
        assert!(claim.check(another, storage, &other, &exporter).is_err());
    }
    program.heard();
    for (part, network) in [(Part::ForClient, NETWORK), (Part::Caller, "another")] {
        let refused = prove(part, storage, network);
        assert!(matches!(refused, Err(NotProved::NoAnswer(_))), "{part:?}");
    }
    assert_eq!(program.heard(), Vec::<&str>::new());
}

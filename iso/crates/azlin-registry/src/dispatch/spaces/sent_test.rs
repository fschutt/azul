//! The entry of a message is read as it was signed.

use azlin_regbase::Way;
use azlin_spaces::{GrantRole, HistoryMode};
use azlin_wire::ids::Cosigner;
use azlin_wire::values::{List, Signatures, SpaceEntryBytes};

use super::super::bed::*;
use super::*;

fn an_entry() -> SentEntry {
    let bed = Bed::new(HistoryMode::Full);
    bed.entry(ALICE, grant(person(BOB), GrantRole::Viewer))
}

#[test]
fn an_entry_is_what_its_signer_wrote() {
    let sent = an_entry();
    let entry = read(&sent).expect("an entry");
    assert_eq!(
        (entry.text.space, entry.text.signer),
        (SPACE, device(ALICE))
    );
    assert_eq!(entry.sig, sent.signatures.as_bytes());
    // The hash is worked out from the bytes. Nobody can send another one beside them.
    let bytes = sent.entry.as_bytes();
    assert_eq!(entry.hash, azlin_spaces::entry_hash(bytes));
}

/// The bytes of an entry of the team log, of no entry at all, and an entry with one byte more.
#[test]
fn other_bytes_are_no_entry() {
    let good = an_entry();
    let mut longer = good.entry.as_bytes().to_vec();
    longer.push(0);
    let mut of_the_team = azlin_teamlog::TEAM_LOG_DOMAIN.as_str().as_bytes().to_vec();
    of_the_team.push(0);
    let text = SPACE_CHAIN_DOMAIN.as_str().len() + 1;
    of_the_team.extend(&good.entry.as_bytes()[text..]);
    for bytes in [longer, of_the_team, vec![0], b"azlin".to_vec()] {
        let sent = SentEntry {
            entry: SpaceEntryBytes::new(bytes).expect("a short text"),
            ..good.clone()
        };
        assert!(matches!(read(&sent), Err(NotAnEntry::Text)));
    }
}

/// Somebody has Anna's paper. It brings a device into her team after a wait, and it makes nobody a manager of a space.
#[test]
fn a_way_back_signs_nothing_in_a_space() {
    let mut sent = an_entry();
    let paper = Cosigner {
        by: CosignedBy::Recovery {
            member: member(ALICE),
            way: Way::Code,
        },
        signatures: Signatures::new(vec![1; 32]).expect("a short signature"),
    };
    sent.cosigners = List::new(vec![paper]).expect("one");
    assert!(matches!(read(&sent), Err(NotAnEntry::SignedByAWayBack)));
}

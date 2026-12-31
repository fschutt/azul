//! When the keys go from a computer that hears "you are out". No server is asked: what it shows stands in the test.

use azlin_client::{
    enroll::OwnDevice,
    first::AzlinText,
    proof::{Disk, OrderedBy, What},
};
use azlin_regbase::Place;
use azlin_seams::{ChainSeq, Hash48, MemberId, OsEntropy, RestoreEpoch, Stamp};
use azlin_session::Ended;
use azul_storage::footprint::Allow;

use super::*;
use crate::state::StateDir;

const ANNA: MemberId = MemberId::from_bytes([7; 16]);

/// A server that was broken into says "you are out" to every laptop of a company. RED when the keys go without a signed entry, and when they stay
/// with one.
#[test]
fn the_keys_go_with_a_signed_entry_and_never_with_a_word() {
    let name = format!("azlin-is-out-{}", std::process::id());
    let state = StateDir::open(&std::env::temp_dir().join(name)).unwrap();
    let state = state.allowing_plain_secrets(Allow::PlainSecrets);
    let folder = AccountFolder::of(&state);
    let line = format!(
        "azlin://203.0.113.7:12611/{}?map={}&account={}",
        "a1".repeat(48),
        "5c".repeat(48),
        "03".repeat(16)
    );
    let Ok(AzlinText::Account(address)) = AzlinText::read(&line) else {
        panic!("the line names an account");
    };
    let own = OwnDevice::draw(&mut OsEntropy).unwrap();
    folder.is_in(address, (&own, ANNA), Vec::new()).unwrap();
    let is_there =
        || matches!(here(&folder).unwrap(), Here::In(_)) && folder.own_device(&address).is_ok();

    for no_proof in [
        Fault::NotConfirmed,
        Fault::SignedOut(Ended::TakenOut),
        Fault::Busy,
    ] {
        assert_eq!(ends(&folder, Err(no_proof.clone())), Err(no_proof));
        assert!(is_there());
    }
    assert_eq!(ends(&folder, Ok(None)), Ok(IfOut::StillIn));
    assert!(is_there(), "a server takes this computer");

    // Anna took the laptop out with her phone.
    let out = Out {
        entry: Place {
            seq: ChainSeq::new(9),
            hash: Hash48::ZERO,
            restores: RestoreEpoch::ZERO,
        },
        by: OrderedBy::Member(ANNA),
        at: Stamp::from_secs(1_800_000_000),
        what: What::Device { disk: Disk::Keep },
    };
    assert_eq!(ends(&folder, Ok(Some(out))), Ok(IfOut::Left(out)));
    assert_eq!(here(&folder).unwrap(), Here::Nobody);
    assert!(folder.own_device(&address).is_err());
    std::fs::remove_dir_all(state.path()).unwrap();
}

use azul_crypto::rng::OsRng;

use super::*;
use crate::testkit::keys;

#[test]
fn a_new_owner_shows_that_the_private_key_is_there() {
    let (here, there) = (ServerId([1; 32]), ServerId([2; 32]));
    let (new, other) = (keys(), keys());
    let Some(Order::NewOwner { owner, proof }) = Order::new_owner(here, &new, &mut OsRng) else { panic!("no proof") };
    assert_eq!(check_new_owner(here, &owner, &proof), Ok(()));
    // for another machine, for another key, and cut
    assert_eq!(check_new_owner(there, &owner, &proof), Err(No::NoProof));
    assert_eq!(check_new_owner(here, &OwnerKey::of(&other.verify_keys()), &proof), Err(No::NoProof));
    assert_eq!(check_new_owner(here, &owner, &HexBytes(proof.0[..proof.0.len() - 1].to_vec())), Err(No::NoProof));
    assert_eq!(check_new_owner(here, &owner, &HexBytes(Vec::new())), Err(No::NoProof));
}

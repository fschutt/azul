//! Signed lists and proofs that OpenSSL made once (`libs/mesh/vectors`, by `make.py` there). The other tests make what they check with this crate, so a change of
//! what is signed would go through them unseen. A version that refuses one of these speaks another format than the versions before it.

use azul_crypto::{rng::OsRng, sig::SigningKeys};

use crate::{
    list::{judge, Refused, Server, Signed},
    proof::{make, make_for_client, Claim, NoProof, NotWanted, Part, EXPORTER_BYTES},
    unhex, Id, NetworkKind, SUITE,
};

/// The exporter of the connection of the kept proofs.
static HERE: [u8; EXPORTER_BYTES] = [7; EXPORTER_BYTES];

fn kept_list(kind: NetworkKind) -> &'static str {
    match kind {
        NetworkKind::Ci => include_str!("../vectors/list-ci.txt"),
        NetworkKind::Proxy => include_str!("../vectors/list-proxy.txt"),
        NetworkKind::Storage => include_str!("../vectors/list-storage.txt"),
    }
}

fn kept_proof(kind: NetworkKind) -> Vec<u8> {
    let text = match kind {
        NetworkKind::Ci => include_str!("../vectors/proof-ci.hex"),
        NetworkKind::Proxy => include_str!("../vectors/proof-proxy.hex"),
        NetworkKind::Storage => include_str!("../vectors/proof-storage.hex"),
    };
    unhex(text.trim_end()).unwrap()
}

/// The keys whose two seeds are this byte, repeated.
fn keys(byte: u8) -> SigningKeys {
    SigningKeys::from_bytes(SUITE, &[byte; 64]).unwrap()
}

fn id(byte: u8) -> Id {
    Id::of(&keys(byte).verify_keys())
}

fn unsigned(text: &str) -> &str {
    &text[..text.rfind("sig ").unwrap()]
}

#[test]
fn a_kept_list_of_each_kind_is_read_and_written_the_same_way_again() {
    let owner = keys(1);
    for kind in NetworkKind::ALL {
        let text = kept_list(kind);
        let read = Signed::open(text, &owner.verify_keys()).unwrap();
        let list = read.list();
        assert_eq!((list.kind, list.network.as_str(), list.serial, list.issued, list.origin), (kind, "main", 7, 1_800_000_000, [0x0a; 16]));
        assert_eq!(list.before, [[0x0b; 48], [0x0c; 48]]);
        let servers = [
            Server { name: "ams.2".to_string(), id: id(3), addresses: Vec::new(), note: String::new() },
            Server { name: "fra1".to_string(), id: id(2), addresses: vec!["203.0.113.10:443".parse().unwrap(), "[2001:db8::10]:8443".parse().unwrap()], note: "a note".to_string() },
        ];
        assert_eq!(list.servers, servers);
        assert_eq!(list.removed.iter().map(|removed| (removed.id, removed.serial)).collect::<Vec<_>>(), [(id(4), 5)]);
        let again = Signed::sign(list.clone(), &owner, &mut OsRng).unwrap();
        assert_eq!(unsigned(again.text()), unsigned(text));
        for asked in NetworkKind::ALL {
            let judged = judge(None, text, asked, "main", &owner.verify_keys());
            assert_eq!(judged.map(|taken| taken.held.stand().serial), if asked == kind { Ok(7) } else { Err(Refused::OtherKind(kind)) }, "{kind} for {asked}");
        }
    }
}

#[test]
fn a_kept_proof_of_each_kind_holds_and_is_written_the_same_way_again() {
    for kind in NetworkKind::ALL {
        let proof = kept_proof(kind);
        let claim = Claim::read(&proof).unwrap();
        assert_eq!((claim.kind, claim.network.as_str(), claim.id), (kind, "main", id(2)));
        for asked in NetworkKind::ALL {
            assert_eq!(claim.check(Part::Caller, asked, &id(3), &HERE), if asked == kind { Ok(()) } else { Err(NoProof::OtherKind(kind)) }, "{kind} for {asked}");
        }
        let again = make(&keys(2), Part::Caller, kind, "main", &id(3), &HERE, &mut OsRng).unwrap();
        let head = 3 + "main".len() + keys(2).verify_keys().to_bytes().len();
        assert_eq!((again.len(), &again[..head]), (proof.len(), &proof[..head]));
    }
}

#[test]
fn a_kept_proof_for_a_client_holds() {
    let proof = unhex(include_str!("../vectors/proof-for-client.hex").trim_end()).unwrap();
    let claim = Claim::read(&proof).unwrap();
    assert_eq!(claim.check_for_client(&id(2), &HERE), Ok(()));
    assert_eq!(claim.check_for_client(&id(3), &HERE), Err(NotWanted::OtherServer));
    assert_eq!(claim.check(Part::Caller, NetworkKind::Storage, &id(2), &HERE), Err(NoProof::NotSigned));
    assert_eq!(make_for_client(&keys(2), &HERE, &mut OsRng).unwrap().len(), proof.len());
}

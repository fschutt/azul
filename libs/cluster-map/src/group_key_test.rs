//! The first identity key of a metadata group gets into the map only with the signature of the server that made it.

use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::sig::SigningKeys;

use super::*;
use crate::fixture::{server, CLUSTER};
use crate::keys::PUBLIC_BYTES;

const T0: i64 = 1_760_000_000;

/// The key for the links of server `n`.
fn link_key(n: u8) -> SigningKeys {
    SigningKeys::from_bytes(SUITE_STRONG_1024, &[n; 64]).expect("a key")
}

fn identity(n: u8) -> PublicKeys {
    PublicKeys::from_bytes(&[n; PUBLIC_BYTES]).expect("a key")
}

fn cluster() -> ClusterName {
    ClusterName::parse(CLUSTER).expect("a name")
}

/// Server `n` with the key that signs for it.
fn row(n: u8) -> Server {
    let public = PublicKeys::from_bytes(&link_key(n).verify_keys().to_bytes()).expect("a key");
    Server {
        link: public.link_id(),
        ..server(u32::from(n), 1)
    }
}

fn made() -> Made {
    Made {
        cluster: cluster(),
        server: 1,
        group: 0,
        key: identity(7),
        made: T0,
    }
}

/// The name of a server's key is the one that the mesh has for it: SHA-384 over its label, a zero byte and the public bytes. The value was
/// computed by another program.
#[test]
fn the_name_of_a_link_key_is_the_one_of_the_mesh() {
    let want = "fd56b6ffec46a23cb42899942ca49a166bc9cd1491ec1f1598f704c08e84b4850ca08c6db07647b7e2b760b274231979";
    assert_eq!(identity(7).link_id().to_string(), want);
}

#[test]
fn the_key_that_the_first_server_made_is_read() {
    let signed = made().sign(&link_key(1)).expect("signs");
    assert_eq!(signed.check(cluster(), &row(1)), Ok(made()));
    let text = serde_json::to_string(&signed).expect("json");
    let read: Signed = serde_json::from_str(&text).expect("the same");
    assert_eq!(read, signed);
}

/// Somebody who can write into the control database puts his own key there. RED when one of his ways gets it past the check: his signature,
/// the signature of another server, the key changed under a good signature, or his public key beside the good signature.
#[test]
fn a_key_that_the_server_did_not_sign_is_refused() {
    let another = Err(NotMade::AnotherKey { server: 1 });
    let his = made().sign(&link_key(9)).expect("signs");
    assert_eq!(his.check(cluster(), &row(1)), another);
    let good = made().sign(&link_key(1)).expect("signs");
    let changed = Signed {
        body: good
            .body
            .replace(&identity(7).to_string(), &identity(8).to_string()),
        ..good.clone()
    };
    let bad = Err(NotMade::BadSignature { server: 1 });
    assert_ne!(changed.body, good.body);
    assert_eq!(changed.check(cluster(), &row(1)), bad);
    let under_his_name = Signed {
        by: his.by.clone(),
        ..good.clone()
    };
    assert_eq!(under_his_name.check(cluster(), &row(1)), another);
    let with_his_signature = Signed {
        sig: his.sig,
        ..good
    };
    assert_eq!(with_his_signature.check(cluster(), &row(1)), bad);
}

/// A text with a good signature is still about one server of one cluster.
#[test]
fn a_text_for_another_place_is_refused() {
    let check = |made: Made, by: u8, server: &Server| {
        let signed = made.sign(&link_key(by)).expect("signs");
        signed.check(cluster(), server)
    };
    let trials = ClusterName::parse("trials").expect("a name");
    let elsewhere = Made {
        cluster: trials,
        ..made()
    };
    assert_eq!(
        check(elsewhere, 1, &row(1)),
        Err(NotMade::OtherCluster {
            server: 1,
            cluster: trials
        })
    );
    // server 2 is in the cluster too, and it speaks only for itself
    assert_eq!(
        check(made(), 2, &row(2)),
        Err(NotMade::OtherServer {
            server: 2,
            named: 1
        })
    );
    let gone = Server {
        state: ServerState::Removed,
        ..row(1)
    };
    assert_eq!(check(made(), 1, &gone), Err(NotMade::Removed { server: 1 }));
}

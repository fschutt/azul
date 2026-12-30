use azlin_keys::SeededEntropy;

use super::*;
use crate::{
    sealed::MORE,
    testing::{send_to, KEY},
};

fn sealed(to: &SendTo, address: &[u8; 32]) -> LinkRequest {
    to.seal(address, &mut SeededEntropy::from_u64(1)).unwrap()
}

fn opened(id: RequestId, key: SealedRequestKey) -> SendBack {
    SendBack::open(&KEY, &Setting::Is(LinkRequest { id, key }))
}

/// Ben sends the signed offer back to Anna. The server would like to read it, and names a key of its own.
#[test]
fn a_server_that_swaps_the_key_of_a_request_gets_no_file() {
    let (anna, server) = (send_to(1), send_to(2));
    let told = sealed(&anna, &KEY);
    assert_eq!(
        opened(told.id, told.key.clone()),
        SendBack::To(Box::new(anna.clone()))
    );
    assert_eq!(SendBack::open(&KEY, &Setting::Unset), SendBack::No);

    // The server knows its own key, the number of the request, and all that was ever sealed. It does not know the key of the link.
    for (key, what) in [
        (sealed(&server, &[0; 32]).key, "sealed with another key"),
        (
            SealedRequestKey::new(server.key.to_bytes()).unwrap(),
            "not sealed at all",
        ),
        (
            sealed(&server, &KEY).key,
            "of an older request of the same link, whose key somebody else has now",
        ),
        (
            sealed(&anna, &[8; 32]).key,
            "of the same request, from another link",
        ),
    ] {
        assert_eq!(opened(anna.request, key), SendBack::Broken, "{what}");
    }
    assert_eq!(opened(server.request, told.key.clone()), SendBack::Broken);
}

#[test]
fn a_changed_or_a_shorter_key_is_none() {
    let anna = send_to(1);
    let whole = sealed(&anna, &KEY).key.as_bytes().to_vec();
    for at in 0..whole.len() {
        let mut changed = whole.clone();
        changed[at] ^= 1;
        let changed = SealedRequestKey::new(changed).unwrap();
        assert_eq!(
            opened(anna.request, changed),
            SendBack::Broken,
            "byte {at} of {}",
            whole.len()
        );
    }
    for length in [1, MORE - 1, MORE, whole.len() - 1] {
        let short = SealedRequestKey::new(whole[..length].to_vec()).unwrap();
        assert_eq!(opened(anna.request, short), SendBack::Broken, "{length}");
    }
}

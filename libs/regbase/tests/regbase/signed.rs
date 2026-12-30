//! Two small things that a person signs: the address of a device ([`PeerAddress`]) and a file for a file
//! request ([`Sent`]).

use azlin_content::PackName;
use azlin_regbase::{
    sender_message, sign_sender, verify_sender, DeviceId, DropId, LeaderTime, NoAddress,
    PeerAddress, PeerId, ProofError, RequestId, Sent, Written,
};

use crate::common::{signing_key, Counting};

const NOW: u64 = 1_800_000_000;

fn at(secs: u64) -> LeaderTime {
    LeaderTime::from_secs(secs)
}

fn address(until: u64) -> PeerAddress {
    PeerAddress::sign(
        DeviceId::from_bytes([2; 16]),
        PeerId::from_bytes([3; 32]),
        at(until),
        &signing_key(1),
        &mut Counting(1),
    )
    .unwrap()
}

/// The server says that Anna's phone is at an address of its own. It has no signature of the phone for that, and
/// with the old one its address is not the one that was signed.
#[test]
fn an_address_that_the_server_changed_is_not_used() {
    let good = address(NOW + 600);
    let key = signing_key(1);
    assert_eq!(
        good.check(key.public(), at(NOW)),
        Ok(PeerId::from_bytes([3; 32]))
    );
    let own = PeerAddress {
        peer: PeerId::from_bytes([9; 32]),
        ..good.clone()
    };
    let of_another_device = PeerAddress {
        device: DeviceId::from_bytes([9; 16]),
        ..good.clone()
    };
    let longer = PeerAddress {
        until: at(NOW + 601),
        ..good.clone()
    };
    for changed in [own, of_another_device, longer] {
        assert_eq!(
            changed.check(key.public(), at(NOW)),
            Err(NoAddress::NotSigned),
            "{changed:?}"
        );
    }
    assert_eq!(
        good.check(signing_key(4).public(), at(NOW)),
        Err(NoAddress::NotSigned)
    );
}

#[test]
fn an_address_counts_for_an_hour_at_most() {
    let key = signing_key(1);
    let check = |until: u64| address(until).check(key.public(), at(NOW)).map(|_| ());
    assert_eq!(check(NOW + 3_600), Ok(()));
    assert_eq!(check(NOW + 3_601), Err(NoAddress::TooLong));
    assert_eq!(check(NOW + 1), Ok(()));
    assert_eq!(check(NOW), Err(NoAddress::Over));
    assert_eq!(check(0), Err(NoAddress::Over));
}

#[test]
fn an_address_reads_back_as_it_was_written() {
    let good = address(NOW + 600);
    assert_eq!(PeerAddress::from_value(&good.to_value()), Ok(good));
}

fn sent() -> Sent {
    Sent {
        request: RequestId::from_bytes([4; 16]),
        drop: DropId::from_bytes([5; 16]),
        length: 1000,
        hash: PackName::from_bytes([6; 32]),
    }
}

/// `azlin-drop-v1`, a zero byte, the request, the id, the length in eight bytes, the hash.
#[test]
fn the_text_of_a_sender_is_pinned() {
    let mut text = b"azlin-drop-v1\0".to_vec();
    text.extend([4; 16]);
    text.extend([5; 16]);
    text.extend([0, 0, 0, 0, 0, 0, 0x03, 0xe8]);
    text.extend([6; 32]);
    assert_eq!(sender_message(&sent()), text);
}

/// Only the mail server may drop into "Inbox". Its signature is over this file in this request.
#[test]
fn a_file_of_somebody_else_is_refused() {
    let mail_server = signing_key(1);
    let signed = sign_sender(&sent(), &mail_server, &mut Counting(9)).unwrap();
    assert_eq!(
        verify_sender(&sent(), mail_server.public(), &signed),
        Ok(())
    );
    let others = [
        Sent {
            request: RequestId::from_bytes([7; 16]),
            ..sent()
        },
        Sent {
            drop: DropId::from_bytes([7; 16]),
            ..sent()
        },
        Sent {
            length: 1001,
            ..sent()
        },
        Sent {
            hash: PackName::from_bytes([7; 32]),
            ..sent()
        },
    ];
    for other in others {
        assert_eq!(
            verify_sender(&other, mail_server.public(), &signed),
            Err(ProofError::Bad),
            "{other:?}"
        );
    }
    let stranger = signing_key(2);
    let own = sign_sender(&sent(), &stranger, &mut Counting(9)).unwrap();
    assert_eq!(
        verify_sender(&sent(), mail_server.public(), &own),
        Err(ProofError::Bad)
    );
}

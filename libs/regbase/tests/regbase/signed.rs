//! Two small things that a person signs: the address of a device ([`PeerAddress`]) and a file for a file
//! request ([`Sent`]).

use azlin_content::PackName;
use azlin_regbase::written::{fields, group};
use azlin_regbase::{
    document_verifier, sender_message, sign_sender, verify_sender, DeviceId, DropId, LeaderTime,
    NoAddress, PeerAddress, PeerId, ProofError, RequestId, Sent, SignatureSet, Written,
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

/// What the server passes on when it writes `new` into field `number` of the address and leaves the signatures as they are.
fn with_field(address: &PeerAddress, number: u64, new: &impl Written) -> PeerAddress {
    let value = address.to_value();
    let mut fields = fields::<4>(&value).unwrap().map(Clone::clone);
    fields[usize::try_from(number).unwrap() - 1] = new.to_value();
    PeerAddress::from_value(&group(fields)).unwrap()
}

/// `azlin-peer-v1`, a zero byte, the device, the address, the time in eight bytes. The text is signed by hand here.
#[test]
fn the_text_of_an_address_is_pinned() {
    let key = signing_key(1);
    let mut body = Vec::new();
    body.extend([2; 16]);
    body.extend([3; 32]);
    body.extend([0, 0, 0, 0, 0x6b, 0x49, 0xd2, 0x00]);
    assert_eq!(NOW, 0x6b49_d200);
    let text = [b"azlin-peer-v1\0".as_slice(), &body].concat();
    let value = address(NOW).to_value();
    let [_, _, _, signatures] = fields::<4>(&value).unwrap();
    let signatures = SignatureSet::from_value(signatures).unwrap();
    assert_eq!(
        key.public().check(&document_verifier(), &text, &signatures),
        Ok(())
    );
    assert_eq!(address(NOW).device(), DeviceId::from_bytes([2; 16]));
    assert_eq!(address(NOW).until(), at(NOW));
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
    let own = with_field(&good, 2, &PeerId::from_bytes([9; 32]));
    let of_another_device = with_field(&good, 1, &DeviceId::from_bytes([9; 16]));
    let longer = with_field(&good, 3, &at(NOW + 601));
    assert_eq!(with_field(&good, 3, &at(NOW + 600)), good, "the control");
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

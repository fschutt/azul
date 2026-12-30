use azlin_regbase::{verify_hello_proof, HardwareSignature, HelloFrom};

use super::*;
use crate::testkit_test::{
    connection, device_key, key, random, with_key, with_token, Broken, ACCOUNT, DEVICE, MEMBER,
};

/// Signs nothing, and remembers what it was asked to sign.
struct Asked(std::cell::RefCell<Vec<Vec<u8>>>);

impl Chip for Asked {
    fn sign(&self, message: &[u8]) -> Result<HardwareSignature, NoSignature> {
        self.0.borrow_mut().push(message.to_vec());
        Ok(HardwareSignature::from_bytes([5; HardwareSignature::LEN]))
    }
}

/// The person has taken the finger away.
struct Refuses;

impl Chip for Refuses {
    fn sign(&self, _: &[u8]) -> Result<HardwareSignature, NoSignature> {
        Err(NoSignature)
    }
}

/// A server in between has one connection to the laptop and one to the real server, and passes on what the
/// laptop has signed.
#[test]
fn the_proof_of_one_connection_is_worth_nothing_on_another() {
    let mine = Signs::Key(device_key());
    let proof = with_key()
        .hello(&connection(1), mine, &mut random())
        .unwrap();
    let id = device_key().public().id();
    let check = |exporter| {
        let from = HelloFrom::Device(DEVICE);
        verify_hello_proof(&from, &ACCOUNT, &exporter, &id, None, &proof)
    };
    assert!(check(connection(1)).is_ok());
    assert!(check(connection(2)).is_err());
}

/// The proof of an app is one for an app, and the one of a paper code is one for a paper code.
#[test]
fn each_of_them_says_hello_as_himself() {
    let id = device_key().public().id();
    let cases = [
        (
            Who::App {
                member: MEMBER,
                key: id,
            },
            HelloFrom::App(MEMBER),
        ),
        (
            Who::Recovering {
                member: MEMBER,
                way: Way::Code,
                key: id,
            },
            HelloFrom::Recovery(MEMBER),
        ),
    ];
    for (who, from) in cases {
        let me = Me {
            account: ACCOUNT,
            who,
        };
        let proof = me
            .hello(&connection(1), Signs::Key(device_key()), &mut random())
            .unwrap();
        for other in [
            HelloFrom::Device(DEVICE),
            HelloFrom::App(MEMBER),
            HelloFrom::Recovery(MEMBER),
        ] {
            let checked = verify_hello_proof(&other, &ACCOUNT, &connection(1), &id, None, &proof);
            assert_eq!(checked.is_ok(), other == from, "{who:?} as {other:?}");
        }
    }
}

/// The person would hear "sign in again" from the server, and the fault is in the program.
#[test]
fn another_key_than_the_one_of_the_device_signs_nothing() {
    let other = key(12);
    let said = with_key().hello(&connection(1), Signs::Key(&other), &mut random());
    assert_eq!(said.unwrap_err(), NotSigned::OtherKey);
    let said = with_key().hello(&connection(1), Signs::Nothing, &mut random());
    assert_eq!(said.unwrap_err(), NotSigned::NoKey);
}

#[test]
fn somebody_without_a_key_has_no_proof() {
    let said = with_token().hello(&connection(1), Signs::Key(device_key()), &mut random());
    assert_eq!(said.unwrap_err(), NotSigned::NoKey);
}

#[test]
fn without_fresh_random_bytes_there_is_no_proof() {
    let said = with_key().hello(&connection(1), Signs::Key(device_key()), &mut Broken);
    assert!(matches!(said, Err(NotSigned::Key(KeyFault::Entropy(_)))));
}

/// Both keys sign the same bytes, and those have the connection in them.
#[test]
fn the_chip_signs_the_same_message_as_the_key() {
    let chip = Asked(std::cell::RefCell::default());
    let both = Signs::KeyAndChip(device_key(), &chip);
    let me = with_key();
    let hello = me.hello(&connection(1), both, &mut random()).unwrap();
    let id = device_key().public().id();
    let purpose = ProofPurpose::Refresh;
    let asks = me
        .asks(
            purpose,
            DEVICE.as_bytes(),
            &id,
            &connection(1),
            both,
            &mut random(),
        )
        .unwrap();
    let from = HelloFrom::Device(DEVICE);
    assert_eq!(
        *chip.0.borrow(),
        [
            hello_message(&from, &ACCOUNT, &connection(1)),
            proof_message(purpose, &ACCOUNT, DEVICE.as_bytes(), &connection(1)),
        ]
    );
    assert!(hello.hardware.is_some());
    assert!(asks.hardware.is_some());
}

/// A proof without the chip would be refused, and the person would not know why.
#[test]
fn a_chip_that_does_not_sign_is_said() {
    let both = Signs::KeyAndChip(device_key(), &Refuses);
    let said = with_key().hello(&connection(1), both, &mut random());
    assert_eq!(said.unwrap_err(), NotSigned::Chip(NoSignature));
}

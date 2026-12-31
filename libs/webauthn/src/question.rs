//! What a person is asked for a passkey, and what comes back.
//!
//! The part of a program that signs an order knows nothing of windows, and the window knows nothing of orders. These types go between the two.
//!
//! *Example.* Anna deletes her account. The order is signed on her laptop, and it takes a passkey. The part that signed it gives a [`PasskeyQuestion`]:
//! the hash of the order, and the ids of the passkeys that she has. The window hands both to the system, and the system shows its own dialog.
//! Anna puts a finger on the sensor, and the window gives back a [`PasskeyAnswer`]. Or she closes the dialog, or the computer has no sensor at all. Then it
//! gives back the reason, a [`NotConfirmed`].

/// Whether the person says yes to one order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasskeyQuestion {
    /// The domain for which the passkeys were made (`azlin.io`). The dialog of the system shows it, and it shows nothing else about the order. So the
    /// program says beside the button what the person confirms.
    pub party: String,
    /// The bytes that the passkey signs: the hash of the order.
    pub challenge: Vec<u8>,
    /// The ids of the passkeys that may answer. A system that got an empty list would offer every passkey of the domain, also the one of another
    /// account.
    pub may_answer: Vec<Vec<u8>>,
}

/// What the passkey said, byte for byte as the system gave it. Nobody has checked it yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasskeyAnswer {
    /// The id of the passkey that answered.
    pub passkey: Vec<u8>,
    pub client_data: Vec<u8>,
    pub auth_data: Vec<u8>,
    pub signature: Vec<u8>,
}

/// The wish for a new passkey.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPasskeyQuestion {
    /// The domain for which it is made (`azlin.io`).
    pub party: String,
    /// Random bytes. They stand in the answer, so an old answer is not taken for a new one.
    pub challenge: Vec<u8>,
    /// The number under which the system keeps the passkey. It is no name and no address.
    pub number: Vec<u8>,
    /// What the system writes beside it, for example "anna@example.com". It stays on the devices of the person.
    pub called: String,
    /// The ids of the passkeys that she has already. A chip that holds one of them makes no second one.
    pub has: Vec<Vec<u8>>,
}

/// A new passkey, byte for byte as the system gave it. Nobody has checked it yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPasskeyAnswer {
    pub passkey: Vec<u8>,
    /// The public key (`SubjectPublicKeyInfo`).
    pub key: Vec<u8>,
    /// Its algorithm, by the number of COSE.
    pub algorithm: i64,
    pub client_data: Vec<u8>,
    pub auth_data: Vec<u8>,
}

/// Why no passkey has answered. Each of them needs other words, because the person does something else next.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotConfirmed {
    /// She closed the dialog of the system. A Mac and a browser give the same answer when none of her passkeys is on this computer: they keep it to
    /// themselves, so that no page learns who somebody is.
    #[error("nobody has confirmed it")]
    SaidNo,
    /// Nobody touched the sensor in time.
    #[error("the time to confirm it is over")]
    TimedOut,
    /// She has passkeys, and none of them is on this computer or on a device beside it. The one on her phone may help.
    #[error("none of your passkeys is on this computer")]
    NoneHere,
    /// Only for a new one: this computer holds one of hers already.
    #[error("this computer has one of your passkeys already")]
    HasOne,
    /// This system has no passkeys, for example Linux, or nobody has set up a finger, a face or a PIN on this computer.
    #[error("this computer cannot ask for a passkey")]
    CannotAsk,
    /// The system does not let this program ask for the passkeys of this domain. The program is not signed as ours, or the page on the domain does not
    /// name it. The person can do nothing about it, and another try gives the same.
    #[error("the system does not let this program use the passkeys of the domain")]
    NotLetThrough,
    /// Something else failed. The text is the one of the system, for the log of the program.
    #[error("the system could not ask for a passkey: {0}")]
    Failed(String),
}

/// Why a passkey that has answered is good for nothing any more. The program says it to the person before it asks her once more, and it never asks twice
/// by itself: a person who sees the same dialog three times confirms the fourth one too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskAgain {
    /// Since the order was signed, somebody else has changed what it is about: the one whom it names, one of those who signed, or the rules. It is
    /// made again behind that change, and it can mean something else now. So the program shows it again too.
    SomebodyElse,
    /// It was signed more than a day ago. Nobody knows whether she still wants it.
    TooOld,
    /// The storage came back from a copy since it was signed. An entry that was lost with that may have counted already, so everybody signs again.
    CameBack,
    /// The program last read the log more than ten minutes ago, and somebody could have been taken out since then. It reads the log again.
    TooLate,
}

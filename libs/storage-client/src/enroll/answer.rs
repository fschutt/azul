//! What a person who was invited sends back, and what she gets for it.
//!
//! Both are long, because the keys and the signatures of today are: about 9,000 and 7,000 bytes. So each is a row of short lines
//! ([`squares`](azlin_enroll::squares)), for a camera or as one text to copy.
//!
//! Neither is a secret. Whoever has read the answer cannot come in with it: the signature that comes back is for the keys in it, and
//! only the device that has made them can use it. Whoever has read what comes back can do nothing with it for the same reason.

use azlin_cbor::{decode, encode, Limits, Value};
use azlin_enroll::{
    phrase_of_answer,
    squares::{cut, read_text, NoRow, What},
    Phrase,
};
use azlin_regbase::{
    written::{case, case_of, fields, group, parts},
    NotRead, Place, SealPublic, SignatureSet, StrongColumns, Written,
};
use azlin_seams::{AccountId, DeviceId, MemberId, Stamp};
use azlin_teamlog::{Op, PublicKeys, TooLong};

use super::invite::Invitation;

/// The form of the bytes of both.
const FORM: u8 = 1;

/// The text is not what it should be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoAnswer {
    /// Example: somebody has pasted the invitation once more.
    #[error(transparent)]
    Text(#[from] NoRow),
    #[error("this text was made by a newer version")]
    Newer,
    #[error("this text is damaged")]
    Damaged,
}

impl From<NotRead> for NoAnswer {
    fn from(_why: NotRead) -> NoAnswer {
        NoAnswer::Damaged
    }
}

fn written(value: &Value) -> Result<Vec<u8>, TooLong> {
    let mut out = vec![FORM];
    out.extend(encode(value, &Limits::OBJECT).map_err(|_| TooLong)?);
    Ok(out)
}

fn value_of(bytes: &[u8]) -> Result<Value, NoAnswer> {
    let (form, rest) = bytes.split_first().ok_or(NoAnswer::Damaged)?;
    if *form != FORM {
        return Err(NoAnswer::Newer);
    }
    decode(rest, &Limits::OBJECT).map_err(|_| NoAnswer::Damaged)
}

fn bytes_in(value: &Value) -> Result<&[u8], NotRead> {
    value.as_bytes().ok_or(NotRead::OtherKind)
}

/// The keys that somebody has made who wants to come in, and the invitation that he has said yes to.
///
/// The six words are made of all of it. So when the words are the same, Anna knows that Bob has said yes to her account, to the role
/// that she has given him, and to her company as the one that can open his files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    invitation: Invitation,
    device: DeviceId,
    device_keys: PublicKeys,
    person_keys: PublicKeys,
    /// All of the above as it was written, or as it came.
    bytes: Vec<u8>,
}

impl Answer {
    pub(super) fn new(
        invitation: Invitation,
        (device, device_keys): (DeviceId, PublicKeys),
        person_keys: PublicKeys,
    ) -> Result<Answer, TooLong> {
        let bytes = written(&group([
            invitation.account.to_value(),
            Value::Bytes(invitation.to_bytes()),
            device.to_value(),
            Value::Bytes(device_keys.columns().to_bytes()),
            Value::Bytes(person_keys.columns().to_bytes()),
        ]))?;
        Ok(Answer {
            invitation,
            device,
            device_keys,
            person_keys,
            bytes,
        })
    }

    #[must_use]
    pub const fn invitation(&self) -> &Invitation {
        &self.invitation
    }

    /// The first device of the person.
    #[must_use]
    pub const fn device(&self) -> DeviceId {
        self.device
    }

    /// The order with which the person comes in. Both sides make the entry from it, so both sign the same bytes.
    pub(super) fn joins(&self) -> Op {
        Op::MemberJoin {
            member: self.invitation.member,
            device: self.device,
            member_keys: self.person_keys.clone(),
            device_keys: self.device_keys.clone(),
            secret: self.invitation.secret.clone(),
        }
    }

    /// The bytes of which the six words are made.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The six words that Bob reads aloud and that Anna's screen shows as well.
    #[must_use]
    pub fn words(&self) -> Phrase {
        phrase_of_answer(&self.bytes)
    }

    /// # Errors
    ///
    /// The bytes are no answer.
    pub fn from_bytes(bytes: &[u8]) -> Result<Answer, NoAnswer> {
        let value = value_of(bytes)?;
        let [account, invitation, device, device_keys, person_keys] = fields(&value)?;
        let keys = |value: &Value| {
            let columns = StrongColumns::from_bytes(bytes_in(value)?);
            let keys = columns.and_then(PublicKeys::from_columns);
            keys.map_err(|_| NotRead::NotAllowed)
        };
        let account = AccountId::from_value(account)?;
        Ok(Answer {
            invitation: Invitation::from_bytes(account, bytes_in(invitation)?)
                .map_err(|_| NoAnswer::Damaged)?,
            device: DeviceId::from_value(device)?,
            device_keys: keys(device_keys)?,
            person_keys: keys(person_keys)?,
            bytes: bytes.to_vec(),
        })
    }

    /// The lines for the squares. Joined with line breaks they are the text that Bob sends.
    ///
    /// # Errors
    ///
    /// The keys are longer than a row of squares holds. No suite of today has such keys.
    pub fn squares(&self) -> Result<Vec<String>, TooLong> {
        cut(What::Person, &self.bytes).map_err(|_| TooLong)
    }

    pub(super) fn from_text(text: &str) -> Result<Answer, NoAnswer> {
        Answer::from_bytes(&read_text(What::Person, text)?)
    }
}

/// What Anna's computer gives back: its signature under the entry with which Bob comes in, and what Bob has to know to make the same
/// entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Welcome {
    /// For whom it is.
    pub member: MemberId,
    /// The device whose keys stand in the entry.
    pub device: DeviceId,
    /// The entry stands behind this one. When somebody else was faster, this place is taken and Bob asks for a new one.
    pub behind: Place,
    /// The time in the entry.
    pub at: Stamp,
    /// The device that has signed.
    pub by: DeviceId,
    pub signatures: SignatureSet,
    /// The recovery key of the company. Bob's key is sealed to it when it is the one that his invitation has named, and to no other.
    pub company: Option<SealPublic>,
}

impl Welcome {
    fn to_bytes(&self) -> Result<Vec<u8>, TooLong> {
        // As every optional value of the protocol is written: case 1 for "there is none", case 2 with the value.
        let company = match &self.company {
            None => case(1, []),
            Some(key) => case(2, [Value::Bytes(key.to_bytes())]),
        };
        written(&group([
            self.member.to_value(),
            self.device.to_value(),
            self.behind.to_value(),
            self.at.to_value(),
            self.by.to_value(),
            self.signatures.to_value(),
            company,
        ]))
    }

    fn from_bytes(bytes: &[u8]) -> Result<Welcome, NoAnswer> {
        let value = value_of(bytes)?;
        let [member, device, behind, at, by, signatures, company] = fields(&value)?;
        let company = match case_of(company)? {
            (1, rest) => {
                let [] = parts(rest)?;
                None
            }
            (2, rest) => {
                let [key] = parts(rest)?;
                let key = SealPublic::from_bytes(bytes_in(key)?);
                Some(key.map_err(|_| NoAnswer::Damaged)?)
            }
            _ => return Err(NoAnswer::Damaged),
        };
        Ok(Welcome {
            member: Written::from_value(member)?,
            device: Written::from_value(device)?,
            behind: Written::from_value(behind)?,
            at: Written::from_value(at)?,
            by: Written::from_value(by)?,
            signatures: Written::from_value(signatures)?,
            company,
        })
    }

    /// The lines for the squares, and joined with line breaks the text for Bob.
    ///
    /// # Errors
    ///
    /// The signatures are longer than a row of squares holds. No suite of today has such ones.
    pub fn squares(&self) -> Result<Vec<String>, TooLong> {
        cut(What::Welcome, &self.to_bytes()?).map_err(|_| TooLong)
    }

    /// Reads the text that Anna has sent.
    ///
    /// # Errors
    ///
    /// The text is something else, or it is not whole.
    pub fn from_text(text: &str) -> Result<Welcome, NoAnswer> {
        Welcome::from_bytes(&read_text(What::Welcome, text)?)
    }
}

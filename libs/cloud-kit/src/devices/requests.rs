//! What came into the file requests of a space, for the app that takes it in.
//!
//! Example: the mail server of `anna@example.org` puts each mail into a request of Anna's space. AzMail reads the list of what lies there,
//! opens each piece with the key of the request, writes the mail into the drive, and has the pieces deleted
//! (`azmail_core::mail_in`). This module is the part that asks the storage and the signed lists.

use azlin_chain::{Home, Position};
use azlin_client::{Found, Instead, Unneeded};
use azlin_known::Read;
use azlin_regbase::{RequestId, Sent, SignatureSet};
use azlin_requests::{key::secret_for, Listed};
use azlin_seams::{MemberId, OsEntropy, SpaceId};
use azlin_spaces::{Grant, GrantRole, Grantee, RequestRow};
use azlin_sync_node::{
    BeforeRecord, DeviceAuthor, Order, RecordAuthor, RecordText, SignedRecord, What, WhichLog, LOG_RECORD_V2,
};
use azlin_wire::{
    ids::{Named, ObjectName},
    values::Setting,
    verbs::{Deleted, InboxFile},
};
use azul_crypto::kem::KemSecret;
use azul_storage::runtime::block_on;

use super::{
    fault::Fault,
    this_device::{HowNew, ThisDevice},
};

/// The requests of one space, as this computer sees them.
#[derive(Clone, Debug)]
pub struct SpaceRequests {
    device: ThisDevice,
    space: SpaceId,
}

/// A file, or a piece of a long one, that lies in a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Came {
    pub listed: Listed,
    /// The signatures of its sender. Without any that can be read there are none, and a request with one sender does not take it then.
    pub signatures: Option<SignatureSet>,
}

impl Came {
    fn of(file: InboxFile) -> Came {
        Came {
            listed: Listed {
                sent: Sent {
                    request: file.request,
                    drop: file.drop,
                    length: file.length.get(),
                    hash: file.hash,
                },
                first: match file.first {
                    Setting::Is(first) => Some(first),
                    Setting::Unset => None,
                },
                at: file.time,
            },
            signatures: match file.sender {
                Setting::Is(signatures) => SignatureSet::from_bytes(signatures.as_bytes()).ok(),
                Setting::Unset => None,
            },
        }
    }
}

impl ThisDevice {
    /// The file requests of a space.
    #[must_use]
    pub fn requests(&self, space: SpaceId) -> SpaceRequests {
        SpaceRequests {
            device: self.clone(),
            space,
        }
    }
}

impl SpaceRequests {
    /// Every request in the signed list of the space, also the ones that have ended: something can lie there still.
    ///
    /// # Errors
    ///
    /// The lists could not be read.
    pub fn all(&self) -> Result<Vec<RequestRow>, Fault> {
        let seen = self.device.space(self.space, HowNew::Minutes)?;
        Ok(seen.list.state().requests().cloned().collect())
    }

    /// The secret half of the key of a request. It is made from the key that the space had when the request was made, so every key of the space
    /// is tried, the newest first.
    ///
    /// `None`: this computer does not have that key of the space. It came later than that key and does not get the older ones, or its keys
    /// are still on their way.
    ///
    /// # Errors
    ///
    /// The keys of the space could not be read.
    pub fn secret(&self, row: &RequestRow) -> Result<Option<KemSecret>, Fault> {
        let seen = self.device.space(self.space, HowNew::Minutes)?;
        let mut epoch = seen.list.state().key_epoch();
        while let Some(number) = epoch {
            if let Read::Known(of_space) = seen.keys.numbered(number) {
                let seal = of_space.k_seal();
                let secret = secret_for(&row.request.key, seal.expose(), &self.space, &row.request.request);
                if secret.is_some() {
                    return Ok(secret);
                }
            }
            epoch = number.prev();
        }
        Ok(None)
    }

    /// The member who was let in to send files to this request. For a mailbox that is the mail server, so a program can name it when something
    /// is wrong with a mail.
    ///
    /// # Errors
    ///
    /// The lists could not be read.
    pub fn sender(&self, request: RequestId) -> Result<Option<MemberId>, Fault> {
        let seen = self.device.space(self.space, HowNew::Minutes)?;
        let of_this = |grant: &&Grant| grant.role == GrantRole::Uploader { request };
        let grant = seen.list.state().active_grants().find(of_this);
        Ok(grant.and_then(|grant| match grant.grantee {
            Grantee::Member(member) | Grantee::External { member, .. } => Some(member),
            Grantee::Group(_) | Grantee::Capability(_) => None,
        }))
    }

    /// What lies in a request, as one server says. Whoever takes it in checks each file ([`azlin_requests::adopt()`]).
    ///
    /// # Errors
    ///
    /// The storage did not give the whole list.
    pub fn files(&self, request: RequestId) -> Result<Vec<Came>, Fault> {
        let list = self
            .device
            .asked(|| Ok(block_on(self.device.client().inbox(request))??))?;
        Ok(list.to_check().into_iter().map(Came::of).collect())
    }

    /// The sealed bytes of a file. `None`: it is not there any more. The caller compares them with the hash that the sender has signed.
    ///
    /// # Errors
    ///
    /// The storage did not answer.
    pub fn read(&self, file: &Sent) -> Result<Option<Vec<u8>>, Fault> {
        let name = name_of(file);
        let found = self.device.asked(|| {
            let part = self.device.client().part(self.space, name.clone(), 0, file.length);
            Ok(block_on(part)??)
        })?;
        Ok(match found {
            Found::Here(part) => Some(part.bytes),
            Found::NotThere => None,
        })
    }

    /// Has these files deleted, with one order that this computer signs, and says which of them stay all the same. An example is a space that
    /// a court has put on hold.
    ///
    /// # Errors
    ///
    /// The storage did not answer. Some of them may be gone; the same call again says which.
    pub fn delete(&self, files: &[Sent]) -> Result<Vec<Sent>, Fault> {
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let names = files.iter().map(|file| Named {
            name: name_of(file),
            hash: file.hash,
        });
        // The mail is in its folder, or a person throws the file away. Which packs the folder is in now only the drive knows, and it has said
        // that enough servers hold them.
        let instead = Instead::NothingWasNeeded;
        let taken = Unneeded::taken_in(self.space, names.collect(), instead).map_err(computer)?;
        let became = self.device.asked(|| {
            let order = self.signed(taken.order())?;
            let order = taken.clone().ordered(order).map_err(computer)?;
            Ok(block_on(self.device.client().delete(&order))??)
        })?;
        let stays = became.to_check().into_iter().filter_map(|(object, became)| match became {
            Deleted::Gone | Deleted::NotThere => None,
            Deleted::Locked { .. }
            | Deleted::NotKnown { .. }
            | Deleted::Changed { .. }
            | Deleted::StillNeeded { .. }
            | Deleted::TooFresh { .. } => Some(object.name),
        });
        let stays: Vec<ObjectName> = stays.collect();
        Ok(files.iter().filter(|file| stays.contains(&name_of(file))).copied().collect())
    }

    /// A record for the log of orders of the space.
    ///
    /// It says that this computer has read no record of that log. It does not read it: only a manager may, and a member who may change files
    /// takes in what came for him too.
    fn signed(&self, order: Order) -> Result<SignedRecord, Fault> {
        let seen = self.device.space(self.space, HowNew::Minutes)?;
        let read = (seen.list.place(), seen.team.place(), seen.list.state().key_epoch());
        let (Some(space_chain), Some(team_log), Some(key_epoch)) = read else {
            return Err(Fault::Computer(String::from("the lists of the space are empty")));
        };
        let own = self.device.own();
        let author = DeviceAuthor {
            home: Home::Here,
            member: self.device.member(&seen.team.at(self.device.now()?))?,
            device: own.id(),
            signer: own.public().signer().id(),
            position: Position { space_chain, team_log },
        };
        let text = RecordText {
            space: self.space,
            log: WhichLog::Orders,
            author: RecordAuthor::Device(author),
            key_epoch,
            before: BeforeRecord::First,
            what: What::Order(order),
        };
        let bytes = text.to_bytes().map_err(computer)?;
        let signed = own.signing_key()?.sign(&LOG_RECORD_V2, &bytes, &mut OsEntropy).map_err(computer)?;
        SignedRecord::new(text, signed.as_bytes().to_vec(), Vec::new()).map_err(computer)
    }
}

fn name_of(file: &Sent) -> ObjectName {
    ObjectName::Drop {
        request: file.request,
        drop: file.drop,
    }
}

/// Something that this program did wrong, or that the computer did not give.
fn computer(why: impl std::fmt::Display) -> Fault {
    Fault::Computer(why.to_string())
}

//! The real storage: its client over azlin/1, with the key of this server.
//!
//! The first contact asks nobody. The admin has accepted the storage in the app that wrote `drive.json`, and the file names the root key
//! and the storage. A server that belongs to somebody else has no list that this root key vouches for.

use std::{path::Path, sync::Arc};

use azlin_client::{
    first::{begin, Begun, Way},
    Account, Client, ClientSettings, Handed as Answer, Limits, NoLink, NoMap, NoStart, NotDone,
};
use azlin_contract::native::Status;
use azlin_seams::SpaceId;
use azlin_session::{Answered, Closed, NotTaken, Refused, Show};
use azlin_wire::{
    refuse::{Forbidden, Missing, NotFound, Refusal, WhyForbidden},
    verbs::RequestUpload,
};
use bytes::Bytes;
use tokio::runtime::{Builder, Runtime};

use super::{
    account::{Renews, ServerAccount, ServerKey},
    link::MailLink,
    storage::{Failure, Handed, Opener, Reach, Storage},
};
use crate::this_program::{platform, version};

/// The folder of the client in the state folder of this program: the newest map of the storage.
const CLIENT_FOLDER: &str = "storage";

const DOWN: Failure = Failure::new(Reach::Down, "storage-down");
const DENIED: Failure = Failure::new(Reach::Refused, "storage-denied");
const TOO_OLD: Failure = Failure::new(Reach::Refused, "program-too-old");
const READ_ONLY: Failure = Failure::new(Reach::Refused, "storage-readonly");
const FOLDER: Failure = Failure::new(Reach::Refused, "state-unusable");
/// Whoever answers is not the storage of `drive.json`.
const OTHER_STORAGE: Failure = Failure::new(Reach::Refused, "storage-other");
/// The storage does not take this file, whatever one does.
const NOT_TAKEN: Failure = Failure::new(Reach::File, "upload-failed");

/// Opens the storage that `drive.json` names.
#[derive(Clone, Copy, Debug, Default)]
pub struct Native;

impl Opener for Native {
    fn open(&self, link: &MailLink, state: &Path) -> Result<Box<dyn Storage>, Failure> {
        let key = ServerKey::read(&link.key).map_err(|why| Failure::new(Reach::Refused, why.code()))?;
        let account = ServerAccount::new(key, version());
        // One thread is enough: this program sends one file after the other.
        let runtime = Builder::new_current_thread().enable_all().build().map_err(|_| FOLDER)?;
        let Way { mut anchors, nodes } = Way::by_text(&link.storage);
        anchors.cluster = Some(link.cluster.clone());
        let settings = ClientSettings {
            folder: state.join(CLIENT_FOLDER),
            anchors,
            nodes,
            version: version(),
            platform: platform(),
            uploads: None,
            limits: Limits::STANDARD,
            provider: Arc::new(azlin_tls::quic::quic_provider()),
        };
        let client = runtime.block_on(start(settings))?;
        let account = Arc::new(account);
        let speaks: Arc<dyn Account> = Arc::<ServerAccount>::clone(&account);
        client.sign_in(speaks);
        Ok(Box::new(Open {
            runtime,
            client,
            account,
            space: link.space,
        }))
    }
}

/// The client of the storage, which knows its servers by the signed list.
async fn start(settings: ClientSettings) -> Result<Client, Failure> {
    let stranger = match begin(settings).await.map_err(|why| not_started(&why))? {
        Begun::Known(client) => return Ok(client),
        Begun::Stranger(stranger) => stranger,
    };
    let why = match stranger.meet().await {
        Ok(met) => match stranger.accept(met).await {
            Ok(client) => return Ok(client),
            Err(not) => {
                let failure = not_done(&not.why);
                not.stranger.stop().await;
                return Err(failure);
            }
        },
        Err(why) => why,
    };
    stranger.stop().await;
    Err(not_done(&why))
}

struct Open {
    runtime: Runtime,
    client: Client,
    account: Arc<ServerAccount>,
    space: SpaceId,
}

impl Open {
    fn renew(&self) -> Result<(), Failure> {
        // This program asks from one place, so none of its other parts asks now.
        let renews = Renews::of(Arc::clone(&self.account)).map_err(|_| DOWN)?;
        match self.runtime.block_on(self.client.refresh(renews)) {
            Err(why) => Err(not_done(&why)),
            Ok(Err(why)) => Err(not_taken(why)),
            Ok(Ok(Answered::Refused(why))) => Err(no_credential(&why)),
            Ok(Ok(Answered::Renewed { .. })) => Ok(()),
            // The servers count more questions of this server than it has asked, and three of them in a row said so.
            Ok(Ok(Answered::AskAgain)) => Err(DOWN),
        }
    }

    /// Makes sure that this server has a credential to show.
    fn signed_in(&self) -> Result<(), Failure> {
        match self.account.show() {
            Show::This(_) => Ok(()),
            Show::ThisAndRenew(_) => {
                // drop: half of its time is left, and the next file asks again
                let _: Result<(), Failure> = self.renew();
                Ok(())
            }
            Show::RenewFirst => self.renew(),
        }
    }
}

impl Storage for Open {
    fn greet(&self) -> Result<(), Failure> {
        self.renew()
    }

    fn hand_over(&self, ask: &RequestUpload, sealed: Vec<u8>) -> Result<Handed, Failure> {
        self.signed_in()?;
        let sent = self.client.upload_to_request(self.space, ask.clone(), Bytes::from(sealed));
        Ok(match self.runtime.block_on(sent).map_err(|why| not_done(&why))? {
            Answer::Stored { stored: _, paper } => Handed::Stored { paper },
            Answer::TooFew => Handed::TooFew,
            Answer::TakenOut => Handed::TakenOut,
            Answer::IdTaken => Handed::IdTaken,
            Answer::Over => Handed::Over,
            Answer::TooManyFiles => Handed::TooManyFiles,
            Answer::TooManyBytes => Handed::TooManyBytes,
            Answer::OtherSender => Handed::OtherSender,
            Answer::NoFirst => Handed::NoFirst,
        })
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // The servers hear a goodbye, and the folder of the client is free for the next one.
        self.runtime.block_on(self.client.stop());
    }
}

fn not_started(why: &NoStart) -> Failure {
    match why {
        NoStart::Map(why) => no_map(why),
        // The limits and the encryption are the ones of this program, so it is a fault of the computer.
        NoStart::Folder(_) | NoStart::Limit(_) | NoStart::Tls(_) | NoStart::NoRuntime => FOLDER,
    }
}

fn no_map(why: &NoMap) -> Failure {
    match why {
        NoMap::NewerThanThisProgram { .. } => TOO_OLD,
        NoMap::NotSigned | NoMap::OtherCluster { .. } | NoMap::Fork { .. } => OTHER_STORAGE,
        // This server is behind. Another one can have the right map.
        NoMap::Older { .. } | NoMap::ReplacedKey { .. } | NoMap::Unreadable { .. } => DOWN,
    }
}

fn not_done(why: &NotDone) -> Failure {
    match why {
        NotDone::Refused(why) => refusal(why.to_ask_next()),
        NotDone::NoNode(link) => match link {
            NoLink::Refused(why) => refusal(why.to_ask_next()),
            NoLink::TurnedAway(status) => turned_away(*status),
            NoLink::OtherVersion => TOO_OLD,
            NoLink::NoneKnown
            | NoLink::OtherNode
            | NoLink::NoProof(_)
            | NoLink::Silent
            | NoLink::Full
            | NoLink::Ended
            | NoLink::NoCredential
            | NoLink::Network(_)
            | NoLink::BadAddress => DOWN,
        },
        NotDone::NoRightAnyMore => DENIED,
        NotDone::Map(why) => no_map(why),
        NotDone::Disk(_) => FOLDER,
        NotDone::Later { .. } | NotDone::NoAnswer(_) | NotDone::Unknown(_) | NotDone::NoMapYet | NotDone::NoWord(_) | NotDone::Stopped => DOWN,
    }
}

fn refusal(why: &Refusal) -> Failure {
    match why {
        Refusal::QuotaExceeded(_) => Failure::new(Reach::Full, "storage-full"),
        Refusal::ClientTooOld(_) | Refusal::UnsupportedVerb(_) => TOO_OLD,
        Refusal::NotFound(NotFound { what: Missing::Request | Missing::Space }) => Failure::new(Reach::Refused, "request-missing"),
        Refusal::Forbidden(Forbidden { why: WhyForbidden::Unpaid | WhyForbidden::ReadOnly }) => READ_ONLY,
        Refusal::Forbidden(_) | Refusal::Revoked(_) => DENIED,
        Refusal::MapStale(_) | Refusal::Overloaded(_) | Refusal::Lagging(_) | Refusal::RetryAfter(_) | Refusal::NotReady(_) => DOWN,
        Refusal::Conflict(_) | Refusal::NotFound(_) | Refusal::BadRequest(_) | Refusal::NotSealed(_) | Refusal::Locked(_) => NOT_TAKEN,
    }
}

/// The server has closed the connection with a word and nothing beside it.
fn turned_away(status: Status) -> Failure {
    match status {
        Status::ClientTooOld | Status::UnsupportedVerb => TOO_OLD,
        Status::Forbidden | Status::Revoked => DENIED,
        Status::QuotaExceeded => Failure::new(Reach::Full, "storage-full"),
        Status::Ok
        | Status::Conflict
        | Status::MapStale
        | Status::Overloaded
        | Status::Lagging
        | Status::RetryAfter
        | Status::NotReady
        | Status::NotFound
        | Status::BadRequest
        | Status::NotSealed
        | Status::Locked => DOWN,
    }
}

/// Why the storage gives this server no credential.
fn no_credential(why: &Refused) -> Failure {
    match why {
        Refused::Update { .. } => TOO_OLD,
        Refused::Closed(Closed::Locked | Closed::Banned) => READ_ONLY,
        Refused::SignInAgain(_) | Refused::NotYet { .. } | Refused::SignInAtTheCompany | Refused::AppEnded => DENIED,
    }
}

fn not_taken(why: NotTaken) -> Failure {
    match why {
        // Two histories of one team: somebody shows a false one.
        NotTaken::OtherHistory => OTHER_STORAGE,
        // The fault of one server. The next question goes to another one.
        NotTaken::Unreadable
        | NotTaken::ForSomebodyElse
        | NotTaken::NotGivenOut(_)
        | NotTaken::Older
        | NotTaken::OlderList
        | NotTaken::GivenUp => DOWN,
    }
}

#[cfg(test)]
#[path = "native_test.rs"]
mod tests;

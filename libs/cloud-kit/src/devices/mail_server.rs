//! A mail server that stores a copy of each mail in a space.
//!
//! The server is no computer of a person. It is an app in the team, and its only right is to put files into one file request of one space.
//! It can read nothing there. So somebody who breaks into the server reads the mails that come after that, and none of the stored ones.
//!
//! Example: Anna's laptop sets up the mail server `mail.example.org` ([`ThisDevice::let_mail_server_in`]).
//!
//! 1. The server has made a key with which it signs each mail, and shows the public half.
//! 2. The laptop makes a file request that takes files from this key alone. The mails are sealed to a key that only the computers of
//!    the space can make again.
//! 3. The laptop writes the server into the team log as an app, with a second key: with that one it signs in at the storage.
//! 4. It gives the app the right to send files to the request.
//!
//! What comes back ([`MailServer`]) goes to the server: the key for signing in, and the public key of the request. Anna brings it there, so
//! no server of the storage can put a public key of its own in the place of this one.
//!
//! **A second time for the same server** it gets a new key for signing in, the request stays, and the old key is taken out. The mails that
//! wait on the server are sealed for this request already.

use std::{fmt, num::NonZeroU32};

use azlin_client::{
    enroll::{take_app_out, NewApp, NoKeys},
    Anchors, NotDone,
};
use azlin_keys::strong::{request::wrap_request_key, Signer};
use azlin_regbase::{new_key_suite, DocumentKey, RequestId, SealPublic, SignerPublic};
use azlin_requests::key::request_key;
use azlin_seams::{
    AccountId, ByteCount, Entropy, Epoch, KeyId, MemberId, MemberKind, OsEntropy, SpaceId,
};
use azlin_spaces::{
    FileRequest, Grant, GrantRole, GrantTo, Grantee, Payer, RequestRow, SpaceOp, SpaceState,
};
use azlin_teamlog::{MemberState, TeamState};
use azlin_wire::{
    values::Envelope,
    verbs::{GrantRevoke, GrantSet, KeyOf, RequestCreate, WrapKind, WrappedKey},
};
use azul_crypto::{kem::KemPublic, policy::Policy};

use super::{
    change::Sends,
    fault::Fault,
    space_change::{too_long, Behind, NotChanged, SpaceOrder},
    this_device::{HowNew, ThisDevice},
};

/// So many bytes may lie in a mailbox that nobody has emptied yet, when the rules of the account say no other number. It is there so that
/// the number has an end: the storage counts what lies there now, and AzMail takes it out.
const MAILBOX: ByteCount = ByteCount::gib(1 << 20);

/// Whether the server goes on with the file request that it had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestIs {
    /// It was made now.
    New,
    /// This server has sent files there before.
    TheOneItHad,
}

/// What a mail server has to get. Whoever has `key` can sign in as this server.
pub struct MailServer {
    /// Which storage it is, by the name of its root key and its own name.
    pub storage: Anchors,
    pub account: AccountId,
    /// The number under which the team log has the server.
    pub member: MemberId,
    /// With this key it signs in.
    pub key: DocumentKey,
    pub space: SpaceId,
    pub request: RequestId,
    /// The mails are sealed to this key.
    pub seal_to: SealPublic,
    pub request_is: RequestIs,
    /// An older key of the server could not be taken out, so whoever has it can still sign in as this server.
    pub old_key_counts: Option<NotChanged>,
}

/// The ids, and never the key.
impl fmt::Debug for MailServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let MailServer {
            member,
            space,
            request,
            ..
        } = self;
        write!(
            f,
            "MailServer({member}, space {space}, request {request}, ***)"
        )
    }
}

impl ThisDevice {
    /// Lets a mail server send files into a space. `sender` is the public half of the key with which it signs each file.
    ///
    /// The person of this computer manages the space, and is an owner or an admin of the account.
    ///
    /// # Errors
    ///
    /// The server was not let in. Another try goes on with the request that is there already.
    pub fn let_mail_server_in(
        &self,
        space: SpaceId,
        sender: &SignerPublic,
    ) -> Result<MailServer, NotChanged> {
        let (request, request_is) = self.request_from(space, sender)?;
        let storage = self.client().storage();
        if storage.cluster.is_none() {
            return Err(Fault::NoAnswer(NotDone::NoMapYet).into());
        }
        let app = NewApp::draw(&mut OsEntropy)?;
        self.changes(Sends::New, |inside, _team| {
            Ok(app.let_in(inside, &mut OsEntropy)?)
        })?;
        let (member, to) = (app.member(), app.public()?.kem);
        self.changes_space(space, GrantSet { space }, |behind| {
            if grant_of(behind.list.state(), &member).is_some() {
                return Ok(None);
            }
            may_send(behind, &request, (member, &to), &mut OsEntropy).map(Some)
        })?;
        let old_key_counts = self.older_out(space, request.request, member).err();
        Ok(MailServer {
            storage,
            account: self.account(),
            member,
            key: app.signing_key()?,
            space,
            request: request.request,
            seal_to: request.key,
            request_is,
            old_key_counts,
        })
    }

    /// The request to which this server sends, or a new one.
    fn request_from(
        &self,
        space: SpaceId,
        sender: &SignerPublic,
    ) -> Result<(FileRequest, RequestIs), NotChanged> {
        let seen = self.space(space, HowNew::Now)?;
        for row in requests_from(seen.list.state(), sender) {
            // A key that the space cannot make again is one of somebody else: he would read the mails, and Anna would not.
            if self.requests(space).secret(row)?.is_some() {
                return Ok((row.request.clone(), RequestIs::TheOneItHad));
            }
        }
        let request = RequestId::generate(&mut OsEntropy).map_err(NoKeys::from)?;
        let key = seen.keys.newest().map_err(NotChanged::NoKey)?.k_seal();
        let key = request_key(new_key_suite(), key.expose(), &space, &request);
        let (key, _) = key.map_err(|why| Fault::Computer(why.to_string()))?;
        let team = seen.team.at(self.now()?);
        let made = mailbox(request, key, sender.clone(), &team);
        self.changes_space(space, RequestCreate { space }, |behind| {
            Ok(match behind.list.state().request(&request) {
                Some(_) => None,
                None => Some(SpaceOrder {
                    op: SpaceOp::RequestSet(made.clone()),
                    keys: Vec::new(),
                }),
            })
        })?;
        Ok((made, RequestIs::New))
    }

    /// Takes out the older keys of a server that has a new one: the app from the team, and its right from the list of the space.
    fn older_out(
        &self,
        space: SpaceId,
        request: RequestId,
        newest: MemberId,
    ) -> Result<(), NotChanged> {
        let (team, list) = self.lists_now(space)?;
        for (app, state) in older_apps(list.state(), &team.at(self.now()?), request, newest) {
            match state {
                MemberState::Invited
                | MemberState::Pending
                | MemberState::Active
                | MemberState::Suspended => {
                    self.changes(Sends::New, |inside, _team| {
                        Ok(take_app_out(inside, &app, &mut OsEntropy)?)
                    })?;
                }
                // An earlier try came this far.
                MemberState::Removed => {}
            }
            self.changes_space(space, GrantRevoke { space }, |behind| {
                Ok(grant_of(behind.list.state(), &app).map(|grant| SpaceOrder {
                    op: SpaceOp::Revoke {
                        grantee: grant.grantee,
                    },
                    keys: Vec::new(),
                }))
            })?;
        }
        Ok(())
    }
}

/// The right that counts now of somebody of this account.
fn grant_of<'a>(list: &'a SpaceState, member: &MemberId) -> Option<&'a Grant> {
    list.grant(&Grantee::Member(*member))
        .filter(|grant| grant.is_active())
}

/// The open requests that take files from this key alone and that have no end.
fn requests_from<'a>(
    list: &'a SpaceState,
    sender: &'a SignerPublic,
) -> impl Iterator<Item = &'a RequestRow> {
    list.requests().filter(move |row| {
        let is_open = row.ended_at.is_none() && row.request.expires.is_none();
        is_open && row.request.writer.as_ref() == Some(sender)
    })
}

/// A request for the mails of one server. It has no end, and takes as much as the rules of the account allow.
fn mailbox(
    request: RequestId,
    key: SealPublic,
    writer: SignerPublic,
    team: &TeamState,
) -> FileRequest {
    let rules = &team.policy().request_policy;
    FileRequest {
        request,
        key,
        writer: Some(writer),
        expires: None,
        most_files: NonZeroU32::new(rules.max_files).unwrap_or(NonZeroU32::MIN),
        most_bytes: rules.max_bytes.min(MAILBOX),
    }
}

/// The right of an app to send files to a request, with the public key of the request sealed to the app. The servers want this envelope from
/// everybody who gives such a right. The mail server does not open it: it gets the public key from this computer.
fn may_send(
    behind: &Behind<'_>,
    request: &FileRequest,
    (app, to): (MemberId, &KemPublic),
    ent: &mut dyn Entropy,
) -> Result<SpaceOrder, NotChanged> {
    let key = KemPublic {
        suite: request.key.suite(),
        bytes: request.key.keys().to_vec(),
    };
    let policy = Policy::strongest().at(behind.now.as_secs());
    let (device, keys) = (behind.me.id(), behind.me.strong()?);
    let signer = Signer {
        device: &device,
        keys: &keys,
    };
    let sealed = wrap_request_key(&policy, &request.request, &key, to, &signer, ent)
        .map_err(NoKeys::from)?;
    Ok(SpaceOrder {
        op: SpaceOp::Grant {
            to: GrantTo::Member(app),
            role: GrantRole::Uploader {
                request: request.request,
            },
            cap_bytes: None,
            payer: Payer::Owner,
        },
        keys: vec![WrappedKey {
            kind: WrapKind::RequestAddress,
            // A request keeps its key, so there is only this number.
            epoch: Epoch::FIRST,
            recipient: KeyId::of_kem(to),
            of: KeyOf::Space {
                space: behind.list.space(),
            },
            envelope: Envelope::new(sealed.to_bytes()).ok_or_else(too_long)?,
        }],
    })
}

/// The other apps that may send files to this request.
fn older_apps(
    list: &SpaceState,
    team: &TeamState,
    request: RequestId,
    newest: MemberId,
) -> Vec<(MemberId, MemberState)> {
    let sends_there = |grant: &&Grant| grant.role == GrantRole::Uploader { request };
    let apps = list
        .active_grants()
        .filter(sends_there)
        .filter_map(|grant| match grant.grantee {
            Grantee::Member(member) if member != newest => {
                let row = team.member(&member)?;
                (row.kind == MemberKind::App).then_some((member, row.state))
            }
            Grantee::Member(_)
            | Grantee::External { .. }
            | Grantee::Group(_)
            | Grantee::Capability(_) => None,
        });
    apps.collect()
}

#[cfg(test)]
#[path = "mail_server_test.rs"]
mod tests;

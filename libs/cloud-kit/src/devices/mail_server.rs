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
//!
//! **Out again** ([`ThisDevice::take_mail_server_out`]): the app leaves the team, and the request ends. The mails that came before stay.

use std::{fmt, num::NonZeroU32};

use azlin_client::{
    enroll::{take_app_out, NewApp, NoKeys},
    Anchors, NotDone,
};
use azlin_regbase::{new_key_suite, DocumentKey, RequestId, SealPublic, SignerPublic};
use azlin_requests::key::request_key;
use azlin_seams::{AccountId, ByteCount, MemberId, MemberKind, OsEntropy, SpaceId};
use azlin_spaces::{
    FileRequest, Grant, GrantRole, GrantTo, Grantee, Payer, RequestRow, SpaceOp, SpaceState,
};
use azlin_teamlog::{MemberState, TeamState};
use azlin_wire::verbs::{GrantRevoke, GrantSet, RequestCreate, RequestRevoke};

use super::{
    change::Sends,
    fault::Fault,
    space_change::{NotChanged, SpaceOrder},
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

/// A mail server that is in the signed lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailServerStands {
    /// The request that takes its mails. AzWorkspace shows the first eight digits of it.
    pub request: RequestId,
    /// The numbers under which the team has it. There are two when an older key could not be taken out, and none when only the request is left.
    pub apps: Vec<MemberId>,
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
        let member = app.member();
        self.changes_space(space, GrantSet { space }, |behind| {
            Ok(match grant_of(behind.list.state(), &member) {
                Some(_) => None,
                None => Some(may_send(request.request, member)),
            })
        })?;
        let old_key_counts = self.apps_out(space, request.request, Some(member)).err();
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

    /// The mail servers that may put mails into a space.
    ///
    /// # Errors
    ///
    /// The lists could not be read.
    pub fn mail_servers(&self, space: SpaceId) -> Result<Vec<MailServerStands>, Fault> {
        let (team, list) = self.lists_now(space)?;
        Ok(standing(list.state(), &team.at(self.now()?)))
    }

    /// Takes the mail server out that sends to `request`. The mails that it has sent stay there until a mail program takes them in.
    ///
    /// Example: somebody broke into `mail.example.org` and has both keys of the server. With the one he cannot sign in any more. With the other one
    /// he can still sign a mail, and a request takes a signed file also from somebody who does not sign in. So the request ends too.
    ///
    /// # Errors
    ///
    /// Something of it is still there. The server stays in [`mail_servers`](Self::mail_servers) until everything is done, and another try goes on.
    pub fn take_mail_server_out(
        &self,
        space: SpaceId,
        request: RequestId,
    ) -> Result<(), NotChanged> {
        self.apps_out(space, request, None)?;
        self.changes_space(space, RequestRevoke { space }, |behind| {
            Ok(ends(behind.list.state(), request))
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

    /// Takes out the apps that may send to a request: each one from the team, and its right from the list of the space. `keeps` is the one with the
    /// new key of the server.
    fn apps_out(
        &self,
        space: SpaceId,
        request: RequestId,
        keeps: Option<MemberId>,
    ) -> Result<(), NotChanged> {
        let (team, list) = self.lists_now(space)?;
        let apps = apps_of(list.state(), &team.at(self.now()?), request);
        for (app, state) in apps {
            if Some(app) == keeps {
                continue;
            }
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

/// The requests for the mails of a server: they are open, have no end, and take files from one key alone.
fn mailboxes(list: &SpaceState) -> impl Iterator<Item = (&RequestRow, &SignerPublic)> {
    list.requests().filter_map(|row| {
        let is_open = row.ended_at.is_none() && row.request.expires.is_none();
        let writer = row.request.writer.as_ref()?;
        is_open.then_some((row, writer))
    })
}

/// Those that take the files of this key.
fn requests_from<'a>(
    list: &'a SpaceState,
    sender: &'a SignerPublic,
) -> impl Iterator<Item = &'a RequestRow> {
    mailboxes(list).filter_map(move |(row, writer)| (writer == sender).then_some(row))
}

fn standing(list: &SpaceState, team: &TeamState) -> Vec<MailServerStands> {
    let stands = |(row, _): (&RequestRow, &SignerPublic)| {
        let request = row.request.request;
        let apps = apps_of(list, team, request).into_iter();
        let apps = apps.filter(|(_, state)| *state != MemberState::Removed);
        MailServerStands {
            request,
            apps: apps.map(|(app, _)| app).collect(),
        }
    };
    mailboxes(list).map(stands).collect()
}

/// The entry that ends a request. `None`: it is over, or there is none with this number.
fn ends(list: &SpaceState, request: RequestId) -> Option<SpaceOrder> {
    let row = list.request(&request)?;
    row.ended_at.is_none().then(|| SpaceOrder {
        op: SpaceOp::RequestEnd { request },
        keys: Vec::new(),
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

/// The right of an app to send files to a request. It brings no key: the mail server gets the public key of the request from this computer.
const fn may_send(request: RequestId, app: MemberId) -> SpaceOrder {
    SpaceOrder {
        op: SpaceOp::Grant {
            to: GrantTo::Member(app),
            role: GrantRole::Uploader { request },
            cap_bytes: None,
            payer: Payer::Owner,
        },
        keys: Vec::new(),
    }
}

/// The apps that may send files to this request.
fn apps_of(
    list: &SpaceState,
    team: &TeamState,
    request: RequestId,
) -> Vec<(MemberId, MemberState)> {
    let sends_there = |grant: &&Grant| grant.role == GrantRole::Uploader { request };
    let apps = list
        .active_grants()
        .filter(sends_there)
        .filter_map(|grant| match grant.grantee {
            Grantee::Member(member) => {
                let row = team.member(&member)?;
                (row.kind == MemberKind::App).then_some((member, row.state))
            }
            Grantee::External { .. } | Grantee::Group(_) | Grantee::Capability(_) => None,
        });
    apps.collect()
}

#[cfg(test)]
#[path = "mail_server_test.rs"]
mod tests;

//! The questions of `azlin/1` and what the node does for each. This part knows who is asking and what he may do;
//! it knows no socket (`door.rs`).
//!
//! Each verb is a function that ends in an answer or in a [`Refused`], and one function sends either of them. It gets
//! an [`super::allowed::Allowed`] with the right that the question needs; there it says how a new one is written.

use std::sync::Arc;
use std::time::Duration;

use azlin_proto::contract4::native::{CONNECTIONS_PER_DEVICE, OPEN_UPLOAD_SESSIONS_PER_DEVICE};
use azlin_regbase::ClientVersion;
use azlin_registry::dispatch::spaces::Message;
use azlin_wire::question::Question;
use azlin_wire::verbs::{
    Adding, Hello, LinkUpdating, LogEntryKind, LogWanted, ObjectClass, Reading, RecordsOf, Wanted,
    WhichSpaces, WhoseRow,
};
use futures::StreamExt;

use super::allowed::{may, Free, Who};
use super::answer::Refused;
use super::between::{After, Behind, Body, ComesFrom, Link, Out};
use super::counts::Counts;
use super::credential::Judge;
use super::limit::in_time;
use super::on_disks::OnDisks;
use super::reply::{tell, Reply};
use super::session::Guest;
use super::store::Store;
use super::told::Told;
use super::uploads::{Keep, Uploads};
// with a name of its own: `log` is also the crate that writes the log of this server
use super::log as space_logs;
use super::{
    guests, heads, links, object_restore, objects, operator, packs, pay, refresh, requests,
    restores, retention, space_list, spaces, team_log, watch,
};

/// The numbers that the verbs go by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    /// An older app than this can only ask for its update.
    pub smallest: ClientVersion,
    pub connections_per_device: u64,
    /// Connections with which people of one network have opened links. A link has no device, and as many people open it as have it.
    pub visitors_per_network: u64,
    pub uploads_per_device: u64,
    pub keep: Keep,
    /// How long a client waits for its answer after the last byte of its question. Then it hears whether nothing was
    /// done or something may have been. A client that waits longer than this knows that the node is gone.
    pub answer: Duration,
    /// How often somebody looks for uploads that nobody comes for any more.
    pub sweep: Duration,
}

impl Rules {
    pub const STANDARD: Rules = Rules {
        // there is no older one yet
        smallest: ClientVersion::new(0, 0, 0),
        connections_per_device: CONNECTIONS_PER_DEVICE,
        // a school behind one address, and the pages of its people go on to the next server when it is full
        visitors_per_network: 256,
        uploads_per_device: OPEN_UPLOAD_SESSIONS_PER_DEVICE,
        keep: Keep {
            open: Duration::from_secs(24 * 3600),
            done: Duration::from_secs(600),
        },
        answer: Duration::from_secs(20),
        sweep: Duration::from_secs(60),
    };
}

/// What the node does behind the door.
pub struct Verbs<S: Store> {
    inner: Arc<Inner<S>>,
}

impl<S: Store> Clone for Verbs<S> {
    fn clone(&self) -> Verbs<S> {
        Verbs {
            inner: Arc::clone(&self.inner),
        }
    }
}

/// What all questions share.
pub(super) struct Inner<S: Store> {
    /// What needs no right. The rest of the store hangs on [`super::allowed::Allowed`].
    pub(super) free: Free<S>,
    pub(super) judge: Judge,
    pub(super) devices: Counts<Who>,
    pub(super) visitors: Counts<ComesFrom>,
    pub(super) uploads: Uploads,
    pub(super) told: Told,
    pub(super) rules: Rules,
}

impl<S: Store> Verbs<S> {
    #[must_use]
    pub fn new(store: S, judge: Judge, rules: Rules) -> Verbs<S> {
        let inner = Inner {
            free: Free::new(store),
            judge,
            devices: Counts::new(rules.connections_per_device),
            visitors: Counts::new(rules.visitors_per_network),
            uploads: Uploads::new(rules.uploads_per_device, rules.keep),
            told: Told::default(),
            rules,
        };
        Verbs {
            inner: Arc::new(inner),
        }
    }

    /// Gives up uploads that nobody comes for any more, as long as there are verbs.
    pub async fn clear_away(self) {
        let (inner, every) = (Arc::downgrade(&self.inner), self.inner.rules.sweep);
        drop(self);
        loop {
            tokio::time::sleep(every).await;
            let Some(inner) = inner.upgrade() else {
                return;
            };
            let left = inner.uploads.sweep();
            inner.forget(left).await;
        }
    }

    #[cfg(test)]
    pub(super) fn inner(&self) -> &Arc<Inner<S>> {
        &self.inner
    }

    /// Takes no more uploads and gives up the ones that are open. The node stops after this.
    pub async fn close(&self) {
        let left = self.inner.uploads.close().await;
        self.inner.forget(left).await;
    }
}

impl<S: Store> Inner<S> {
    async fn forget(&self, left: Vec<OnDisks>) {
        if left.is_empty() {
            return;
        }
        log::info!(target: "azlin::native", "azlin/1: {} uploads without a commit are given up", left.len());
        let all = futures::stream::iter(&left);
        all.for_each_concurrent(16, |written| self.free.forget(written))
            .await;
    }

    async fn hello_and_after(
        &self,
        guest: &Guest,
        ask: Hello,
        body: &mut impl Body,
        out: &mut impl Out,
    ) -> After {
        let said = self.hello(guest, ask, body).await;
        let done = said.is_ok();
        let status = tell(&self.free, said, out).await;
        match (guest.session(), status) {
            // the credential that was refused was a new one, and the old one still holds
            (Some(_), Ok(_)) if done => After::Known,
            (Some(_), _) => After::Same,
            (None, Ok(_)) if done => After::Same,
            // whoever shows something that does not hold gets no second try on this connection
            (None, Ok(status)) => After::End(status),
            // he left
            (None, Err(_)) => After::Same,
        }
    }
}

impl<S: Store> Inner<S> {
    /// What comes of a question. For each one that needs a right, [`Inner::enter`] comes before its handler, and the
    /// handler gets what `enter` made.
    async fn said(
        self: &Arc<Self>,
        guest: &Guest,
        question: Question,
        body: &mut impl Body,
        out: &mut impl Out,
    ) -> Result<Reply<S>, Refused> {
        match question {
            // the first changes the connection and the second one goes on for days, so both are answered before this
            Question::Hello(_) | Question::Watch(_) => Err(Refused::SecondCaller),
            Question::Ping(ask) => self.ping(guest, ask).await,
            Question::MapGet(ask) => self.map_get(guest, ask),
            Question::RestoreGet(ask) => match ask.of {
                WhoseRow::Own => restores::restore_get(self.enter(guest, &ask).await?, ask).await,
                WhoseRow::InSpace { .. } => {
                    restores::restore_get_in_space(self.enter(guest, &ask).await?, ask).await
                }
            },
            Question::PackPut(ask) => {
                packs::pack_put(self.enter(guest, &ask).await?, ask, body).await
            }
            Question::PackCommit(ask) => {
                packs::pack_commit(self.enter(guest, &ask).await?, ask).await
            }
            // what came in through a request needs another right than the files of the space
            Question::ObjectGet(ask) => match &ask.object {
                Wanted::Drop { .. } => {
                    objects::request_file_get(self.enter(guest, &ask).await?, ask).await
                }
                Wanted::Pack { .. } | Wanted::Repository { .. } | Wanted::Restore { .. } => {
                    objects::object_get(self.enter(guest, &ask).await?, ask).await
                }
            },
            Question::ObjectList(ask) => match ask.class {
                ObjectClass::Drop => {
                    let allowed = self.enter(guest, &ask).await?;
                    objects::object_list::<S, may::Change>(allowed, ask).await
                }
                ObjectClass::Pack | ObjectClass::Repository | ObjectClass::Records => {
                    let allowed = self.enter(guest, &ask).await?;
                    objects::object_list::<S, may::Read>(allowed, ask).await
                }
            },
            Question::ObjectDelete(ask) => {
                objects::object_delete(self.enter(guest, &ask).await?, body).await
            }
            Question::HeadGet(ask) => heads::head_get(self.enter(guest, &ask).await?, ask).await,
            Question::HeadSet(ask) => {
                heads::head_set(self.enter(guest, &ask).await?, ask, body).await
            }
            Question::HeadList(ask) => heads::head_list(self.enter(guest, &ask).await?, ask).await,
            // a message, and the word that a pack has the old ones, need two rights
            Question::LogAppend(ask) => match ask.kind {
                LogEntryKind::Message => {
                    space_logs::message(self.enter(guest, &ask).await?, ask, body).await
                }
                LogEntryKind::TidyUp => {
                    space_logs::tidy_up(self.enter(guest, &ask).await?, ask, body).await
                }
            },
            Question::LogGet(ask) => match &ask.what {
                LogWanted::Records {
                    of: RecordsOf::Comments { .. },
                    ..
                } => space_logs::comments(self.enter(guest, &ask).await?, ask).await,
                LogWanted::Records {
                    of: RecordsOf::Orders,
                    ..
                } => space_logs::orders(self.enter(guest, &ask).await?, ask).await,
                LogWanted::Records {
                    of: RecordsOf::Named { .. },
                    ..
                }
                | LogWanted::Ends
                | LogWanted::SignedEnds { .. }
                | LogWanted::GuestsOfKey { .. } => {
                    space_logs::log_get(self.enter(guest, &ask).await?, ask).await
                }
            },
            Question::LockSet(ask) => {
                retention::lock_set(self.enter(guest, &ask).await?, body).await
            }
            Question::HoldSet(ask) => {
                retention::hold_set(self.enter(guest, &ask).await?, body).await
            }
            Question::LockGet(ask) => {
                retention::lock_get(self.enter(guest, &ask).await?, ask).await
            }
            Question::ObjectRestore(ask) => {
                object_restore::object_restore(self.enter(guest, &ask).await?, body).await
            }
            Question::ObjectVerify(ask) => {
                object_restore::object_verify(self.enter(guest, &ask).await?, body).await
            }
            Question::RestoreAsOf(ask) => {
                object_restore::restore_as_of(self.enter(guest, &ask).await?, ask, body).await
            }
            Question::SpaceCreate(ask) => {
                let allowed = self.enter(guest, &ask).await?;
                spaces::change(allowed, Message::SpaceCreate, body).await
            }
            Question::SpaceKeyRotate(ask) => {
                let allowed = self.enter(guest, &ask).await?;
                spaces::change(allowed, Message::SpaceKeyRotate, body).await
            }
            Question::SpaceHistorySet(ask) => {
                let allowed = self.enter(guest, &ask).await?;
                spaces::change(allowed, Message::SpaceHistorySet, body).await
            }
            Question::GrantSet(ask) => {
                let allowed = self.enter(guest, &ask).await?;
                spaces::change(allowed, Message::GrantSet, body).await
            }
            Question::GrantRevoke(ask) => {
                let allowed = self.enter(guest, &ask).await?;
                spaces::change(allowed, Message::GrantRevoke, body).await
            }
            Question::RetentionSet(ask) => {
                let allowed = self.enter(guest, &ask).await?;
                spaces::change(allowed, Message::RetentionSet, body).await
            }
            Question::RequestCreate(ask) => {
                let allowed = self.enter(guest, &ask).await?;
                spaces::change(allowed, Message::RequestCreate, body).await
            }
            Question::RequestRevoke(ask) => {
                let allowed = self.enter(guest, &ask).await?;
                spaces::change(allowed, Message::RequestRevoke, body).await
            }
            Question::SpaceChainGet(ask) => {
                spaces::space_chain_get(self.enter(guest, &ask).await?, ask).await
            }
            Question::SpaceKeyGet(ask) => {
                spaces::space_key_get(self.enter(guest, &ask).await?, ask).await
            }
            Question::KeysAdd(ask) => spaces::keys_add(self.enter(guest, &ask).await?, body).await,
            Question::TeamLogAppend(ask) => match ask.adding {
                Adding::Member => {
                    let allowed = self.enter(guest, &ask).await?;
                    team_log::team_log_append::<S, may::Signed>(allowed, ask, body).await
                }
                Adding::Invited { .. } | Adding::First { .. } => {
                    let allowed = self.enter(guest, &ask).await?;
                    team_log::team_log_append::<S, may::Joining>(allowed, ask, body).await
                }
                Adding::Recovering => {
                    let allowed = self.enter(guest, &ask).await?;
                    team_log::team_log_append::<S, may::Recovering>(allowed, ask, body).await
                }
            },
            Question::TeamLogGet(ask) => match ask.reading {
                Reading::Member => {
                    let allowed = self.enter(guest, &ask).await?;
                    team_log::team_log_get::<S, may::Member>(allowed, ask).await
                }
                Reading::Recovering => {
                    let allowed = self.enter(guest, &ask).await?;
                    team_log::team_log_get::<S, may::Recovering>(allowed, ask).await
                }
            },
            Question::DeviceRemove(ask) => {
                team_log::device_remove(self.enter(guest, &ask).await?, ask, body).await
            }
            Question::MemberGet(ask) => guests::member_get(self, guest, ask).await,
            Question::PackCancel(ask) => packs::pack_cancel(self.enter(guest, &ask).await?).await,
            Question::SessionRefresh(ask) => {
                let allowed = self.enter(guest, &ask).await?;
                refresh::session_refresh(allowed, guest.exporter(), body, out).await
            }
            Question::MemberAssert(ask) => {
                refresh::member_assert(self.enter(guest, &ask).await?).await
            }
            Question::EntitlementPut(ask) => {
                pay::entitlement_put(self.enter(guest, &ask).await?, ask, body).await
            }
            Question::PriceList(_) => pay::price_list(self.free.prices()),
            // The order has a signature of its own. It also comes through while this server is about to stop.
            Question::NodeOrder(ask) => {
                let asks = operator::Asks {
                    trust: self.free.map_keys(),
                    now: crate::util::now(),
                    began: guest.began(),
                };
                operator::node_order(self.free.desks(), asks, ask, body).await
            }
            Question::PushRegister(ask) => {
                watch::push_register(self.enter(guest, &ask).await?, ask, body).await
            }
            Question::SpaceList(ask) => match ask.which {
                WhichSpaces::Mine => {
                    space_list::space_list(self.enter(guest, &ask).await?, ask).await
                }
                WhichSpaces::WithoutManager { without } => {
                    let allowed = self.enter(guest, &ask).await?;
                    space_list::without_manager(allowed, without, ask.after).await
                }
            },
            Question::LinkCreate(ask) => {
                links::link_create(self.enter(guest, &ask).await?, ask, body).await
            }
            // whoever writes into a space gives its live folders their new version
            Question::LinkUpdate(ask) => match &ask.change {
                LinkUpdating::Repoint { .. } => {
                    let allowed = self.enter(guest, &ask).await?;
                    links::link_update::<S, may::Change>(allowed, ask, body).await
                }
                LinkUpdating::Options
                | LinkUpdating::Audience { .. }
                | LinkUpdating::Rotate { .. }
                | LinkUpdating::Pause
                | LinkUpdating::Resume => {
                    let allowed = self.enter(guest, &ask).await?;
                    links::link_update::<S, may::Manage>(allowed, ask, body).await
                }
            },
            Question::LinkRevoke(ask) => {
                links::link_revoke(self.enter(guest, &ask).await?, ask).await
            }
            Question::LinkList(ask) => links::link_list(self, guest, ask).await,
            Question::LinkResolve(ask) => {
                links::link_resolve(self.enter(guest, &ask).await?, guest, ask).await
            }
            Question::LinkLogin(ask) => {
                links::link_login(self.enter(guest, &ask).await?, guest, ask, body).await
            }
            Question::RequestUpload(ask) => {
                requests::request_upload(self.enter(guest, &ask).await?, ask, body).await
            }
            Question::InboxList(ask) => requests::inbox_list(self, guest, ask).await,
            // they need the registry of the accounts, the logs of the spaces, or the shards one by one
            Question::DeviceEnrollBegin(_)
            | Question::ShardPut(_)
            | Question::ShardForward(_)
            | Question::ObjectLocate(_)
            | Question::ReplicateStream(_)
            | Question::ReplicaStatus(_)
            | Question::SpacePromote(_) => Err(Refused::NotBuilt),
        }
    }
}

impl<S: Store> Behind for Verbs<S> {
    type Guest = Guest;

    fn enter(&self, link: Link) -> Guest {
        Guest::new(link)
    }

    async fn answer(
        &self,
        guest: &Guest,
        question: Question,
        body: &mut impl Body,
        out: &mut impl Out,
    ) -> After {
        let inner = &self.inner;
        let said = match question {
            Question::Hello(ask) => return inner.hello_and_after(guest, ask, body, out).await,
            Question::Watch(ask) => return watch::answer(inner, guest, ask, body, out).await,
            question if question.verb().only_reads() => {
                let work = inner.said(guest, question, body, out);
                in_time(inner.rules.answer, Refused::TooFew, work).await
            }
            // a question that writes knows itself from when on something may have been done
            question => inner.said(guest, question, body, out).await,
        };
        // drop: that the client left changes nothing for the others on this connection
        let _ = tell(&inner.free, said, out).await;
        After::Same
    }
}

#[cfg(test)]
#[path = "verbs_test.rs"]
mod tests;

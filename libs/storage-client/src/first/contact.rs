//! From a stranger to a client: the first list of the servers, its check, and the copy that stays on this device.

use std::fmt;

use azlin_cluster_map::{
    address::fingerprint, names::RootId, open::Refused as NoMap, seeds::SeedList,
};
use azlin_known::Read;
use azlin_wire::{
    question::Answered,
    verbs::{HasMap, MapBody, MapGet},
};
use azul_crypto::rng::OsRng;
use bytes::Bytes;

use super::way::node;
use crate::{
    claimed::Claimed,
    client::{unwritable, Client, NoStart},
    disk::{Name, Trouble},
    fault::{Lost, NoLink, NotDone},
    link::{Broke, Proven, Sending},
    node::NodeAt,
    nodes::Whom,
    settings::ClientSettings,
};

/// What a start finds.
pub enum Begun {
    /// This device was here before: it has the map of the storage, or the list that somebody has accepted.
    Known(Client),
    /// It was never here.
    Stranger(Stranger),
}

/// Starts a client for the storage of these settings. It connects to nobody yet.
///
/// # Errors
/// As [`Client::start`]. Also when the list on this device is not one of this storage. A program that began anew then would ask the
/// person to accept a storage that she has accepted already, and nobody would look at that question any more.
pub async fn begin(settings: ClientSettings) -> Result<Begun, NoStart> {
    let client = Client::start(settings).await?;
    if client.chart.epoch().is_some() {
        return Ok(Begun::Known(client));
    }
    match client.from_kept_list().await {
        Ok(true) => Ok(Begun::Known(client)),
        Ok(false) => Ok(Begun::Stranger(Stranger { client })),
        Err(why) => {
            // So that the folder is free again when the program tells the person about it.
            client.stop().await;
            Err(why)
        }
    }
}

/// Somebody who has not accepted this storage yet. It has no way to sign in and none to upload.
pub struct Stranger {
    client: Client,
}

impl fmt::Debug for Stranger {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("Stranger")
    }
}

impl Stranger {
    /// Asks the servers who runs the storage. They hear no name and no credential. Whatever they answer is checked against the root
    /// key of the settings, and nobody else is believed.
    ///
    /// # Errors
    /// Nobody answers, or no answer is right. [`NotDone::Map`] with [`NoMap::NotSigned`] says that a server answered which belongs
    /// to somebody else.
    pub async fn meet(&self) -> Result<Met, NotDone> {
        let asking = Box::pin(self.client.ask_who_runs_it());
        self.client.until_stopped(asking).await
    }

    /// The person has said yes to what [`Met`] says. From now on this device knows the storage, also after a restart.
    ///
    /// # Errors
    /// The list could not be written down, or it is of another storage. The stranger comes back with the reason.
    pub async fn accept(self, met: Met) -> Result<Client, Box<NotAccepted>> {
        match self.client.go_by(&met).await {
            Ok(()) => Ok(self.client),
            Err(why) => Err(Box::new(NotAccepted {
                stranger: self,
                met,
                why,
            })),
        }
    }

    /// The person has said no, or closes the window. Nothing of the storage is kept.
    pub async fn stop(self) {
        self.client.stop().await;
    }
}

/// A list that was accepted and could not be kept.
#[derive(Debug)]
pub struct NotAccepted {
    pub stranger: Stranger,
    pub met: Met,
    pub why: NotDone,
}

impl fmt::Display for NotAccepted {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.why.fmt(out)
    }
}

impl std::error::Error for NotAccepted {}

/// Who runs a storage, by a list that its root key vouches for. Only a check makes one.
#[derive(Clone, PartialEq, Eq)]
pub struct Met {
    list: SeedList,
    /// The list as it came, for the disk.
    signed: Vec<u8>,
    by: NodeAt,
}

impl fmt::Debug for Met {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Met")
            .field("list", &self.list)
            .field("by", &self.by)
            .finish_non_exhaustive()
    }
}

impl Met {
    /// Who runs it, as they call themselves. **Anybody can choose any name for a storage of his own.** What tells two storages with
    /// one name apart is [`Met::fingerprint`], so an app shows both.
    #[must_use]
    pub fn operator(&self) -> &str {
        &self.list.operator
    }

    /// The name of the storage at its operator.
    #[must_use]
    pub fn cluster(&self) -> &str {
        &self.list.cluster
    }

    #[must_use]
    pub const fn root(&self) -> RootId {
        self.list.root
    }

    /// The short form of the root key, which the operator tells his customers another way.
    #[must_use]
    pub fn fingerprint(&self) -> String {
        fingerprint(&self.list.root)
    }

    /// The server that has answered.
    #[must_use]
    pub const fn by(&self) -> NodeAt {
        self.by
    }

    /// The servers that a stranger may ask, with all of their addresses.
    #[must_use]
    pub fn seeds(&self) -> Vec<NodeAt> {
        nodes_of(&self.list)
    }
}

fn nodes_of(list: &SeedList) -> Vec<NodeAt> {
    let seeds = list.seeds.iter();
    let all = seeds.flat_map(|seed| seed.udp.iter().flat_map(move |&at| node(at, seed.key)));
    all.collect()
}

impl Client {
    /// Asks one server after the other as a stranger, until one has a list that opens under our root key.
    async fn ask_who_runs_it(&self) -> Result<Met, NotDone> {
        let tour = self.nodes.tour(Whom::Anybody, &mut OsRng);
        let tour = tour.map_err(NotDone::NoNode)?;
        let mut left: Vec<NodeAt> = tour.once(&self.limits).collect();
        let mut last = NotDone::NoNode(NoLink::NoneKnown);
        while !left.is_empty() {
            let reached = Box::pin(self.pool.stranger(left.clone(), &self.nodes)).await;
            let (at, node) = match reached {
                Ok(reached) => reached,
                // None of those that are left answers.
                Err((_, why)) => return Err(first_of(last, NotDone::NoNode(why))),
            };
            left.retain(|other| *other != at);
            match Box::pin(self.ask_one(at, node)).await {
                Ok(met) => return Ok(met),
                // The operator has signed it, and no other server has one that this program reads.
                Err(why @ NotDone::Map(NoMap::NewerThanThisProgram { .. })) => return Err(why),
                Err(NotDone::Stopped) => return Err(NotDone::Stopped),
                Err(why) => last = first_of(last, why),
            }
        }
        Err(last)
    }

    async fn ask_one(&self, at: NodeAt, node: Proven) -> Result<Met, NotDone> {
        let greeted = Box::pin(self.pool.greet(node, HasMap::Never, None)).await;
        let link = greeted.map_err(NotDone::NoNode)?;
        let question = MapGet { has: HasMap::Never };
        let sending = Sending::new(question, Bytes::new()).ok_or_else(unwritable)?;
        let answered = link.ask(&sending, self.limits.answer).await;
        // The next question is asked by somebody with a name, on a connection of its own.
        link.close();
        let (said, signed) = match answered {
            Ok((Answered::Done(said), signed)) => (said, signed),
            Ok((Answered::Refused(why), _)) => return Err(NotDone::Refused(Claimed::new(why))),
            Err(Broke::NotSent) => return Err(NotDone::NoNode(NoLink::Ended)),
            Err(Broke::Lost(lost)) => return Err(NotDone::NoAnswer(lost)),
        };
        match said.body {
            MapBody::Seeds => {}
            // A stranger gets the list and no more. A server that says something else is broken.
            MapBody::Map | MapBody::Same => return Err(NotDone::NoAnswer(Lost::Odd)),
        }
        let check = self.chart.seeds_opener();
        let checking = move || check(&signed).map(|list| (list, signed));
        let checked = self.tasks.blocking(checking).await;
        let (list, signed) = checked
            .map_err(|_| NotDone::Stopped)?
            .map_err(NotDone::Map)?;
        let names = [list.operator.as_str(), list.cluster.as_str()];
        if !names.into_iter().all(is_shown_as_written) {
            let why = "a name in it has signs that show it as another name".to_string();
            return Err(NotDone::Map(NoMap::Unreadable { why }));
        }
        Ok(Met {
            list,
            signed,
            by: at,
        })
    }

    /// Checks a list once more, writes it down, and goes by it from then on. A [`Met`] of another storage ends here.
    async fn go_by(&self, met: &Met) -> Result<(), NotDone> {
        let (check, signed) = (self.chart.seeds_opener(), met.signed.clone());
        let written = self.on_disk(move |folder| {
            let list = check(&signed)?;
            Ok::<_, NoMap>(folder.write(Name::Seeds, &signed).map(|()| list))
        });
        let written = written.await?.map_err(NotDone::Map)?;
        self.know(&written.map_err(NotDone::Disk)?);
        Ok(())
    }

    /// Whether this device has a list that somebody has accepted. From then on the client goes by it.
    async fn from_kept_list(&self) -> Result<bool, NoStart> {
        let check = self.chart.seeds_opener();
        let kept = self.on_disk(move |folder| match folder.read(Name::Seeds) {
            Read::NotThere => Ok(None),
            Read::NotKnown(why) => Err(NoStart::Folder(Trouble::NotReadable(why))),
            Read::Known(bytes) => check(&bytes).map(Some).map_err(NoStart::Map),
        });
        // Nobody has the client yet, so nobody has stopped it.
        match kept.await.map_err(|_| NoStart::NoRuntime)?? {
            Some(list) => {
                self.know(&list);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Goes by a list that was checked. The servers of the text are asked no more, unless they stand in it: one that was taken out
    /// of the storage since then gets nothing. An operator who names no seeds leaves us with those that we have.
    fn know(&self, list: &SeedList) {
        self.chart.meets(list);
        let nodes = nodes_of(list);
        if !nodes.is_empty() {
            self.nodes.set_mapped(nodes);
        }
    }
}

/// Whether a person sees the letters of `name` in the order in which they stand there. A stranger has written it, and she reads it
/// before she says yes. Example: behind U+202E, `nilzA` is shown as `Azlin`.
fn is_shown_as_written(name: &str) -> bool {
    let turns = |c| matches!(u32::from(c), 0x2028 | 0x2029 | 0x202A..=0x202E | 0x2066..=0x2069);
    !name.chars().any(|c| c.is_control() || turns(c))
}

/// Which of two reasons a person hears. That a server belongs to somebody else says more than that the next one is silent.
fn first_of(before: NotDone, now: NotDone) -> NotDone {
    if matches!(before, NotDone::Map(_)) {
        before
    } else {
        now
    }
}

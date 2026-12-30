//! Two devices give the same name to different bytes while the servers cannot reach each other and choose a new leader.
//!
//! ```text
//!  laptop ──► server 1 (leads) ─┐ cut │ server 2 ◄── phone
//!                               └─────┼ server 3
//! ```
//!
//! Both devices send a pack and want the name `log/2` for it. Server 1 takes the wish of the laptop into its log and is cut off from
//! the others in the same moment. They choose server 2, and it gets the wish of the phone. Then the network is whole again, or it is
//! cut in another place. Whatever happens, one of the two gets the name, the other one hears `conflict` with the hash of the bytes
//! that have it, and nobody ever sees other bytes under this name.
//!
//! A device asks again until it knows what became of its wish, as the client does it: an answer that got lost is a question, and
//! "nothing of it was done" is a promise that the simulation checks. So is the answer to `pack_cancel`: after "it is gone" the
//! upload never gets the name, also when its commit still lies in the log of a server that is cut off.
//!
//! The servers and the devices are in [`super::site`].

use std::time::Duration;

use azinit::s3d::native::mark::Mark;
use azinit::s3d::native::names::Place;
use azlin_content::pack::pack_name;
use azlin_content::PackName;
use azlin_regbase::{AccountId, MemberId, RepositoryName, SpaceId};
use azlin_wire::ids::{ObjectClass, ObjectName, UploadId};
use azlin_wire::refuse::{Conflict, Lost, Missing, NotFound, Refusal, RetryAfter, WhyWait};
use azlin_wire::values::ReadBytes;
use azlin_wire::verbs::{Cancelled, HowMuch, ObjectGet, ObjectGetAnswer};

use super::group::Counts;
use super::share::Setup;
use super::site::{pack, runs, Heard, Person, Report, Site};

const ACCOUNT: AccountId = AccountId::from_bytes([0xa1; 16]);
const SPACE: SpaceId = SpaceId::from_bytes([1; 16]);
/// A device that knows nothing after so long has found a fault.
const KNOWS_AFTER: Duration = Duration::from_secs(120);
/// How long the group has at the end to bring every server to the same state.
const REST: Duration = Duration::from_secs(8);

/// So many people of one account who write in the same space.
fn together(devices: usize) -> Vec<Person> {
    let person = |number: usize| Person {
        account: ACCOUNT,
        space: SPACE,
        member: MemberId::from_bytes([u8::try_from(number + 1).expect("a few devices"); 16]),
    };
    (0..devices).map(person).collect()
}

fn name(number: u64) -> ObjectName {
    ObjectName::Repository {
        name: RepositoryName::parse(&format!("log/{number}")).expect("a name"),
    }
}

/// What a device sends. Nobody else sends the same bytes.
fn bytes(device: usize, number: u64) -> Vec<u8> {
    pack(&format!("what device {device} wants as number {number}"))
}

// ---- one device ----

/// What a device knows about a name that it wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Knows {
    /// Its bytes have the name.
    Mine,
    /// Other bytes have it, with this hash.
    Other(PackName),
    /// Its bytes do not have the name, and they do not get it unless the device asks again.
    NotDone,
    Unsure,
}

/// Whether bytes can get a name out of what was asked before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Can {
    Never,
    Perhaps,
}

/// An upload that waits for its name.
#[derive(Debug, Clone, Copy)]
struct Open {
    server: u64,
    id: UploadId,
    /// `Perhaps`: its commit was asked for, and nobody said what became of it.
    can: Can,
}

/// A device that wants a name for its bytes.
struct Wish<'a> {
    site: &'a Site,
    device: usize,
    name: ObjectName,
    bytes: Vec<u8>,
    open: Option<Open>,
    /// Of the uploads that it does not follow any more.
    behind: Can,
}

impl<'a> Wish<'a> {
    fn new(site: &'a Site, device: usize, number: u64) -> Wish<'a> {
        Wish {
            site,
            device,
            name: name(number),
            bytes: bytes(device, number),
            open: None,
            behind: Can::Never,
        }
    }

    /// What it knows when the last answer did not say more.
    fn so_far(&self) -> Knows {
        let open = self.open.map_or(Can::Never, |open| open.can);
        match (self.behind, open) {
            (Can::Never, Can::Never) => Knows::NotDone,
            (Can::Perhaps, _) | (_, Can::Perhaps) => Knows::Unsure,
        }
    }

    /// It follows its upload no more.
    fn leaves(&mut self) {
        if let Some(Open {
            can: Can::Perhaps, ..
        }) = self.open.take()
        {
            self.behind = Can::Perhaps;
        }
    }

    /// Asks once for the name. The bytes go to `server` when no server has them from this device.
    async fn ask(&mut self, server: u64) -> Result<Knows, String> {
        let device = self.device;
        let open = match self.open {
            Some(open) => open,
            None => {
                let class = ObjectClass::Repository;
                let put = self.site.put(device, server, class, &self.bytes);
                match put.await? {
                    Heard::Done(answer, _) => Open {
                        server,
                        id: answer.upload,
                        can: Can::Never,
                    },
                    // Nobody sees bytes without a name, so it does not matter what became of them.
                    Heard::Lost
                    | Heard::Refused(
                        Refusal::RetryAfter(RetryAfter {
                            why: WhyWait::TooFew | WhyWait::Node,
                            ..
                        }),
                        _,
                    ) => return Ok(self.so_far()),
                    Heard::Refused(other, _) => {
                        return Err(format!("a pack was refused: {other:?}"));
                    }
                }
            }
        };
        self.open = Some(open);
        let commit = self.site.commit(device, open.server, open.id, &self.name);
        match commit.await? {
            Heard::Done(_, _) => {
                self.open = None;
                Ok(Knows::Mine)
            }
            Heard::Refused(
                Refusal::Conflict(Conflict {
                    with: Lost::OtherBytes { hash },
                }),
                _,
            ) => {
                self.open = None;
                Ok(Knows::Other(hash))
            }
            // of this question nothing was done
            Heard::Refused(
                Refusal::RetryAfter(RetryAfter {
                    why: WhyWait::TooFew,
                    ..
                }),
                _,
            ) => Ok(self.so_far()),
            Heard::Lost
            | Heard::Refused(
                Refusal::RetryAfter(RetryAfter {
                    why: WhyWait::Node, ..
                }),
                _,
            ) => {
                self.site.unsure();
                self.open = Some(Open {
                    can: Can::Perhaps,
                    ..open
                });
                Ok(Knows::Unsure)
            }
            // the upload ended with a commit whose answer got lost, so the bytes have to be sent once more
            Heard::Refused(
                Refusal::NotFound(NotFound {
                    what: Missing::Upload,
                }),
                _,
            ) if open.can == Can::Perhaps => {
                self.leaves();
                Ok(Knows::Unsure)
            }
            Heard::Refused(other, _) => Err(format!("a name was refused: {other:?}")),
        }
    }

    /// Takes its upload back.
    async fn gives_up(&mut self) -> Result<Knows, String> {
        let Some(open) = self.open else {
            return Ok(self.so_far());
        };
        let cancel = self.site.cancel(self.device, open.server, open.id);
        match cancel.await? {
            Heard::Done(answer, _) => match answer.outcome {
                // from here on this upload never gets the name
                Cancelled::Now => {
                    self.open = None;
                    Ok(self.so_far())
                }
                Cancelled::Committed => {
                    self.open = None;
                    Ok(Knows::Mine)
                }
                Cancelled::NotThere => {
                    self.leaves();
                    Ok(self.so_far())
                }
            },
            Heard::Lost | Heard::Refused(Refusal::RetryAfter(_), _) => {
                self.leaves();
                Ok(self.so_far())
            }
            Heard::Refused(other, _) => Err(format!("a cancel was refused: {other:?}")),
        }
    }

    /// Asks again until it is known who has the name. Now and then the device goes to another server and begins there once more.
    async fn until_known(&mut self, mut server: u64) -> Result<Knows, String> {
        let (site, device) = (self.site, self.device);
        let end = tokio::time::Instant::now() + KNOWS_AFTER;
        while tokio::time::Instant::now() < end {
            let knows = self.ask(server).await?;
            let what = match knows {
                Knows::Mine => "the name is mine",
                Knows::Other(_) => "somebody else has the name",
                Knows::NotDone => "not done",
                Knows::Unsure => "not known",
            };
            site.group.note(&format!(
                "device {device} hears from server {server}: {what}"
            ));
            match knows {
                Knows::Mine | Knows::Other(_) => return Ok(knows),
                Knows::NotDone | Knows::Unsure => {}
            }
            tokio::time::sleep(Duration::from_millis(500 + site.group.below(1_000))).await;
            if site.group.below(2) == 0 {
                match self.gives_up().await? {
                    Knows::Mine => return Ok(Knows::Mine),
                    Knows::Other(_) | Knows::NotDone | Knows::Unsure => {}
                }
                server = site.any_server();
            }
        }
        Err(format!(
            "device {device} does not know after {KNOWS_AFTER:?} who has the name"
        ))
    }
}

// ---- the end of a course ----

/// Whose bytes a server gives out under a name. `None`: it says that there is no such object.
async fn read(site: &Site, server: u64, name: &ObjectName) -> Result<Option<PackName>, String> {
    let ask = ObjectGet {
        space: SPACE,
        object: name.clone().into(),
        from: ReadBytes::new(0).expect("the beginning"),
        much: HowMuch::ToTheEnd,
    };
    match site
        .ask::<ObjectGetAnswer>(0, server, ask, Vec::new())
        .await?
    {
        Heard::Done(answer, body) if pack_name(&body) == answer.hash => Ok(Some(answer.hash)),
        Heard::Done(_, _) => Err(format!(
            "server {server} gives out bytes that do not fit to their hash"
        )),
        Heard::Refused(
            Refusal::NotFound(NotFound {
                what: Missing::Object,
            }),
            _,
        ) => Ok(None),
        Heard::Refused(other, _) => Err(format!(
            "server {server} does not read although all is well: {other:?}"
        )),
        Heard::Lost => Err("an answer got lost although all is well".to_string()),
    }
}

/// Which bytes have the name after everything. Every server has the same in its own database, and says the same.
async fn at_the_end(site: &Site, name: &ObjectName) -> Result<Option<PackName>, String> {
    let place = Place::object(&ACCOUNT, &SPACE, name);
    let (bucket, key) = (place.bucket().as_str(), place.key());
    let mut all = Vec::new();
    for server in 1..=site.group.size() {
        let row = site.group.has(server, |db| db.object(bucket, key, false));
        let row = row.map_err(|why| why.to_string())?;
        let has = match row {
            None => None,
            Some(row) => Some(
                Mark::parse(&row.etag)
                    .ok_or_else(|| format!("no mark of an object: {}", row.etag))?
                    .hash,
            ),
        };
        let says = read(site, server, name).await?;
        if says != has {
            return Err(format!("server {server} has {has:?} and says {says:?}"));
        }
        all.push(has);
    }
    let first = all.first().copied().flatten();
    if all.iter().any(|one| *one != first) {
        return Err(format!("the servers do not have the same: {all:?}"));
    }
    Ok(first)
}

/// Whether what a device was told is so at the end. An object never changes, so this holds from the moment in which it was told.
fn was_told_the_truth(
    device: usize,
    number: u64,
    knows: Knows,
    there: Option<PackName>,
) -> Result<(), String> {
    let mine = pack_name(&bytes(device, number));
    let holds = match knows {
        Knows::Mine => there == Some(mine),
        Knows::Other(hash) => hash != mine && there == Some(hash),
        Knows::NotDone => there != Some(mine),
        Knows::Unsure => true,
    };
    if holds {
        Ok(())
    } else {
        Err(format!(
            "device {device} was told {knows:?} about the name {number}, and at the end it is {there:?}"
        ))
    }
}

// ---- the courses ----

/// Both courses of a seed, for the suite.
pub(super) fn run(seed: u64) -> Vec<(&'static str, Report)> {
    vec![
        ("one name", one_name(seed, Counts::WithMostOfAll)),
        ("many names", many_names(seed, Counts::WithMostOfAll)),
    ]
}

/// Opens the servers and lets the devices do their course.
fn with_servers<F>(seed: u64, devices: usize, counts: Counts, course: F) -> Report
where
    F: AsyncFnOnce(&Site) -> (Option<usize>, Vec<String>),
{
    runs(async {
        let servers = 3 + 2 * (seed % 2);
        match Site::open(servers, together(devices), seed, counts, Setup::PLENTY).await {
            Ok(site) => {
                let (winner, problems) = course(&site).await;
                Report {
                    winner,
                    ..site.report(seed, problems)
                }
            }
            Err(why) => Report {
                seed,
                servers,
                problems: vec![why],
                ..Report::default()
            },
        }
    })
}

/// Two devices want one name while the network is cut and another server becomes the leader.
fn one_name(seed: u64, counts: Counts) -> Report {
    with_servers(seed, 2, counts, async |site| {
        match both_want_it(site).await {
            Ok(winner) => (Some(winner), Vec::new()),
            Err(why) => (None, vec![why]),
        }
    })
}

/// Who got the name. An error is a fault of the servers.
async fn both_want_it(site: &Site) -> Result<usize, String> {
    let group = &site.group;
    // the first name is there while all is well
    match Wish::new(site, 0, 1).ask(site.any_server()).await? {
        Knows::Mine => {}
        other => {
            return Err(format!(
                "a name is not there although all is well: {other:?}"
            ))
        }
    }
    let old = group.leads_now().ok_or("nobody leads")?;
    let cut = site.small_part_with(old);
    let after_the_change = group.below(2) == 0;
    if group.below(3) == 0 {
        group.noise(Duration::from_secs(2));
    }
    let laptop = async {
        tokio::time::sleep(Duration::from_millis(group.below(40))).await;
        // half of them ask the server that is about to lose its place
        let server = if group.below(2) == 0 {
            old
        } else {
            site.any_server()
        };
        Wish::new(site, 0, 2).until_known(server).await
    };
    let phone = async {
        if after_the_change {
            site.until_another_leads(old).await;
        } else {
            tokio::time::sleep(Duration::from_millis(group.below(120))).await;
        }
        Wish::new(site, 1, 2).until_known(site.any_server()).await
    };
    let network = async {
        // a pack needs some hundred milliseconds until it has its name
        tokio::time::sleep(Duration::from_millis(group.below(500))).await;
        group.cut(cut);
        site.until_another_leads(old).await;
        tokio::time::sleep(Duration::from_millis(group.below(4_000))).await;
        if group.below(2) == 0 {
            // the new leader loses its place as well, and whoever was cut off first can lead now
            if let Some(leader) = group.leads_now() {
                let parts = site.small_part_with(leader);
                group.cut(parts);
                tokio::time::sleep(Duration::from_millis(500 + group.below(4_000))).await;
            }
        }
        group.whole();
    };
    let (laptop, phone, ()) = tokio::join!(laptop, phone, network);
    let (laptop, phone) = (laptop?, phone?);
    let winner = match (laptop, phone) {
        (Knows::Mine, Knows::Other(_)) => 0,
        (Knows::Other(_), Knows::Mine) => 1,
        (Knows::Mine, Knows::Mine) => {
            return Err("both devices were told that the name is theirs".to_string());
        }
        (Knows::Other(one), Knows::Other(two)) => {
            return Err(format!(
                "nobody has the name: one device was told of {one}, the other of {two}"
            ));
        }
        (Knows::NotDone | Knows::Unsure, _) | (_, Knows::NotDone | Knows::Unsure) => {
            return Err("a device gave up".to_string());
        }
    };
    tokio::time::sleep(REST).await;
    let there = at_the_end(site, &name(2)).await?;
    was_told_the_truth(0, 2, laptop, there)?;
    was_told_the_truth(1, 2, phone, there)?;
    Ok(winner)
}

/// How many devices want the same names, and how many names there are.
const DEVICES: usize = 3;
const NAMES: u64 = 12;

/// Three devices want the same twelve names while the network changes for twenty seconds. Each asks once for each name and then
/// takes its upload back if it does not know more. What it was told has to be so at the end.
fn many_names(seed: u64, counts: Counts) -> Report {
    with_servers(seed, DEVICES, counts, async |site| {
        let devices = (0..DEVICES).map(|device| wants_all(site, device));
        let (told, ()) = tokio::join!(futures::future::join_all(devices), storms(site));
        tokio::time::sleep(REST).await;
        let mut problems = Vec::new();
        let mut there = Vec::new();
        for number in 1..=NAMES {
            match at_the_end(site, &name(number)).await {
                Ok(has) => there.push((number, has)),
                Err(why) => problems.push(why),
            }
        }
        for (device, told) in told.into_iter().enumerate() {
            let told = match told {
                Ok(told) => told,
                Err(why) => {
                    problems.push(why);
                    continue;
                }
            };
            for (number, knows) in told {
                let has = there.iter().find(|(of, _)| *of == number);
                let truth = has.map(|(_, has)| was_told_the_truth(device, number, knows, *has));
                if let Some(Err(why)) = truth {
                    problems.push(why);
                }
            }
        }
        (None, problems)
    })
}

/// One device asks once for each name, and says what it knows in the end.
async fn wants_all(site: &Site, device: usize) -> Result<Vec<(u64, Knows)>, String> {
    let group = &site.group;
    let mut told = Vec::new();
    for number in 1..=NAMES {
        tokio::time::sleep(Duration::from_millis(group.below(1_500))).await;
        let mut wish = Wish::new(site, device, number);
        let knows = match wish.ask(site.any_server()).await? {
            knows @ (Knows::Mine | Knows::Other(_)) => knows,
            Knows::NotDone | Knows::Unsure => wish.gives_up().await?,
        };
        group.note(&format!("device {device}, name {number}: {knows:?}"));
        told.push((number, knows));
    }
    Ok(told)
}

/// Twenty seconds in which the network is cut in some place, is whole again, and loses answers.
async fn storms(site: &Site) {
    let group = &site.group;
    while group.time() < 20_000 {
        tokio::time::sleep(Duration::from_millis(300 + group.below(2_000))).await;
        match group.below(5) {
            0 => group.noise(Duration::from_secs(1)),
            1 | 2 => group.whole(),
            3 => {
                if let Some(leader) = group.leads_now() {
                    let parts = site.small_part_with(leader);
                    group.cut(parts);
                }
            }
            _ => {
                let parts = (0..group.size()).map(|_| group.below(2)).collect();
                group.cut(parts);
            }
        }
    }
    group.whole();
}

#[cfg(test)]
#[path = "names_test.rs"]
mod tests;

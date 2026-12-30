//! `azctl test native`: real storage servers and the real client, each in a process of its own.
//!
//! Ten tests, each `--rounds` times, the fifth and the sixth once. The last four need `--azdrive`:
//!
//! 1. `a_pack_goes_in_and_comes_back`: a client stores a pack, commits it, moves the head to a new signed entry
//!    of the log and ends. A head that needs a pack which nobody has stored is refused. A second client on another
//!    device reads the pack and the entry. Every byte is the same.
//! 2. `a_node_killed_in_the_middle_loses_nothing_that_was_acknowledged`: three servers, and one gets SIGKILL
//!    in the middle of an upload, `--kills` times ([`kills`]). What the client was told is there afterwards, and
//!    what it was not told is there whole or not at all. The next kill waits until every piece is at home.
//! 3. `a_wrong_key_gets_nothing`: a server with another key than the client knows, a person whose account has
//!    nothing to do with the space, and three things that no server may take: a proof by another key, a proof from another
//!    connection, and a credential that another storage has signed. Each is tried beside a right one that does work.
//! 4. `a_second_server_that_dies_too_early_costs_time_and_no_data`: the second server is killed before the
//!    pieces of what was written without the first one are at home, `--second-kills` times ([`second`]). The
//!    storage may stand still until it is back, and then everything is there.
//! 5. `three_datacenters_go_on_without_one`: the second test with six kills, on one server in each of three
//!    datacenters. The two others take over the pieces of the missing one only after some minutes.
//! 6. `a_cluster_grows_from_two_servers_to_four`: it begins with two and takes in the others while it runs
//!    ([`grow`]). Two and four have a server without a vote on the metadata. It has to have the metadata all the
//!    same, serve, and rebuild pieces.
//! 7. `one_device_signs_in_and_syncs_a_folder_on_a_real_node`: the program `azdrive`, as a person has it, gets
//!    the line of the storage, makes an account and syncs a folder. A second computer gets every byte, and one
//!    that was taken out gets nothing ([`devices`]).
//! 8. `a_second_person_gets_the_files_and_loses_them`: somebody else comes in with an invitation, gets the files, and
//!    then loses them, and after that the account too ([`colleagues`]).
//! 9. `the_paper_locks_the_old_devices_out_and_waits`: every computer is stolen, and a new one comes back with the paper
//!    ([`lost`]).
//! 10. `a_synced_folder_survives_kills`: the seventh on three servers, and `--sync-kills` times a server or the
//!    program is killed in the middle of a sync ([`device_kills`]).
//!
//! In each round of the first six a person opens an account of his own and lets a second computer in, as with the apps
//! ([`people`]). No node trusts a key of the test.
//!
//! ```text
//! cargo build -p azctl --features dev,native-test
//! azctl test native --folder /tmp/native-1
//! azctl test native --folder /tmp/native-2 --only a_node_killed_in_the_middle_loses_nothing_that_was_acknowledged --kills 50 --seed 7
//! azctl test native --folder /tmp/native-3 --only one_device_signs_in_and_syncs_a_folder_on_a_real_node --azdrive target/debug/azdrive
//! ```
//!
//! This process calls no function of the store and none of the client library. It starts processes, passes
//! datagrams on ([`relay`]), kills, and compares files and the lines that the clients print. On Linux a run
//! counts only when every node says that its locks are closed, as they are on a server.
//!
//! `--folder` holds what the run saw (`report.jsonl`) and the orders and error output of each client. When a
//! test fails, the run ends there and the environment stays, stopped, with the logs of its nodes.

pub mod client;
pub mod colleagues;
pub mod computer;
pub mod computers;
pub mod device;
pub mod device_kills;
pub mod devices;
pub mod entries;
pub mod grow;
pub mod home;
pub mod joining;
pub mod keys;
pub mod kills;
pub mod leaving;
pub mod lost;
pub mod nodes;
pub mod opening;
pub mod orders;
pub mod pack;
pub mod people;
pub mod pieces;
pub mod plan;
pub mod relay;
pub mod report;
pub mod round;
pub mod second;
pub mod tree;
pub mod verdict;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use azlin_proto::outcome::Evidence;
use azlin_proto::units::{ByteSize, Millis, Secs};
use azlin_regbase::SpaceId;

use client::{Client, End};
use devices::Lines;
use nodes::{Cluster, Locks, Nodes};
use orders::{Comes, FailureKind, KnownNode, Line, Names, Orders, Pause, Shows, Step, Told};
use people::Person;
use pieces::ChunkId;
use report::{Event, Files, Times};
use verdict::{kept_at, Found, HeadIs, Ledger, Outcome, Shown, Up};

use super::Suite;
use crate::ctl::dev;

/// One of the tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
#[value(rename_all = "snake_case")]
pub enum Which {
    APackGoesInAndComesBack,
    ANodeKilledInTheMiddleLosesNothingThatWasAcknowledged,
    AWrongKeyGetsNothing,
    ASecondServerThatDiesTooEarlyCostsTimeAndNoData,
    ThreeDatacentersGoOnWithoutOne,
    AClusterGrowsFromTwoServersToFour,
    OneDeviceSignsInAndSyncsAFolderOnARealNode,
    ASecondPersonGetsTheFilesAndLosesThem,
    ThePaperLocksTheOldDevicesOutAndWaits,
    ASyncedFolderSurvivesKills,
}

/// The clusters of a run, one after the other, and the tests that each has.
const PLAN: [(Cluster, &[Which]); 6] = [
    (Cluster::OneServer, &[Which::APackGoesInAndComesBack]),
    (
        Cluster::ThreeServers,
        &[
            Which::AWrongKeyGetsNothing,
            Which::ANodeKilledInTheMiddleLosesNothingThatWasAcknowledged,
            Which::ASecondServerThatDiesTooEarlyCostsTimeAndNoData,
        ],
    ),
    (
        Cluster::ThreeDatacenters,
        &[Which::ThreeDatacentersGoOnWithoutOne],
    ),
    (
        Cluster::Growing,
        &[Which::AClusterGrowsFromTwoServersToFour],
    ),
    (
        Cluster::OneServer,
        &[
            Which::OneDeviceSignsInAndSyncsAFolderOnARealNode,
            Which::ASecondPersonGetsTheFilesAndLosesThem,
            Which::ThePaperLocksTheOldDevicesOutAndWaits,
        ],
    ),
    (Cluster::ThreeServers, &[Which::ASyncedFolderSurvivesKills]),
];

impl Which {
    /// How often it runs. With a datacenter for each server a write waits for minutes, and a cluster grows only
    /// once, so once is enough for both.
    fn rounds(self, asked: u32) -> u32 {
        match self {
            Which::ThreeDatacentersGoOnWithoutOne | Which::AClusterGrowsFromTwoServersToFour => {
                asked.min(1)
            }
            Which::APackGoesInAndComesBack
            | Which::ANodeKilledInTheMiddleLosesNothingThatWasAcknowledged
            | Which::AWrongKeyGetsNothing
            | Which::ASecondServerThatDiesTooEarlyCostsTimeAndNoData
            | Which::OneDeviceSignsInAndSyncsAFolderOnARealNode
            | Which::ASecondPersonGetsTheFilesAndLosesThem
            | Which::ThePaperLocksTheOldDevicesOutAndWaits
            | Which::ASyncedFolderSurvivesKills => asked,
        }
    }

    /// Whether its devices are the program `azdrive`, which is built on its own.
    fn needs_azdrive(self) -> bool {
        match self {
            Which::OneDeviceSignsInAndSyncsAFolderOnARealNode
            | Which::ASecondPersonGetsTheFilesAndLosesThem
            | Which::ThePaperLocksTheOldDevicesOutAndWaits
            | Which::ASyncedFolderSurvivesKills => true,
            Which::APackGoesInAndComesBack
            | Which::ANodeKilledInTheMiddleLosesNothingThatWasAcknowledged
            | Which::AWrongKeyGetsNothing
            | Which::ASecondServerThatDiesTooEarlyCostsTimeAndNoData
            | Which::ThreeDatacentersGoOnWithoutOne
            | Which::AClusterGrowsFromTwoServersToFour => false,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Which::APackGoesInAndComesBack => "a_pack_goes_in_and_comes_back",
            Which::ANodeKilledInTheMiddleLosesNothingThatWasAcknowledged => {
                "a_node_killed_in_the_middle_loses_nothing_that_was_acknowledged"
            }
            Which::AWrongKeyGetsNothing => "a_wrong_key_gets_nothing",
            Which::ASecondServerThatDiesTooEarlyCostsTimeAndNoData => {
                "a_second_server_that_dies_too_early_costs_time_and_no_data"
            }
            Which::ThreeDatacentersGoOnWithoutOne => "three_datacenters_go_on_without_one",
            Which::AClusterGrowsFromTwoServersToFour => "a_cluster_grows_from_two_servers_to_four",
            Which::OneDeviceSignsInAndSyncsAFolderOnARealNode => {
                "one_device_signs_in_and_syncs_a_folder_on_a_real_node"
            }
            Which::ASecondPersonGetsTheFilesAndLosesThem => {
                "a_second_person_gets_the_files_and_loses_them"
            }
            Which::ThePaperLocksTheOldDevicesOutAndWaits => {
                "the_paper_locks_the_old_devices_out_and_waits"
            }
            Which::ASyncedFolderSurvivesKills => "a_synced_folder_survives_kills",
        }
    }
}

/// What a run does.
#[derive(Debug, Clone)]
pub struct Args {
    /// These tests only; empty: all.
    pub only: Vec<Which>,
    pub rounds: u32,
    /// Kills in each round of the second test.
    pub kills: u32,
    /// How often in each round of the fourth test two servers are killed.
    pub second_kills: u32,
    /// How often in each round of the eighth test something is killed in the middle of a sync.
    pub sync_kills: u32,
    /// The program `azdrive`, a build with `test-hooks`: the devices of the last four tests.
    pub azdrive: Option<PathBuf>,
    /// The number that the plan of the kills is made from.
    pub seed: u64,
    /// The folder of the run. It must not be there yet.
    pub folder: PathBuf,
}

/// How long a client may take for its steps when nothing is in its way.
const PATIENCE: Duration = Duration::from_secs(60);
/// How long a node may take for the connection of a client that only reads. All nodes are on this computer.
const CONNECT: Duration = Duration::from_secs(2);
/// Within this time a read has its answer when the nodes that run have four pieces or more of it.
const AT_ONCE: Duration = Duration::from_secs(5);
/// The same for the first read of a new client, which has to find a server that answers first.
const FIRST_AT_ONCE: Duration = Duration::from_secs(10);
/// How long the process of a client may live longer than its patience: the last try of a step begins within it,
/// a new device reads the log back for up to 30 seconds, and the process seals packs and says goodbye.
const TO_END: Duration = Duration::from_secs(120);
/// [`run`] has looked before it started anything.
const NO_AZDRIVE: &str = "this test needs --azdrive";
/// About how long the pack of the first and the third test is.
const PACK: ByteSize = ByteSize::kb(2_500);
/// The number of a pack that no test stores.
const NEVER_SENT: u32 = u32::MAX;

/// Runs the tests of `args`.
///
/// # Errors
/// The cluster cannot be started or stopped, or the folder of the run not be written. What a test finds is
/// in the suite and no error.
pub async fn run(args: &Args) -> anyhow::Result<Suite> {
    let fault = anyhow::Error::msg;
    let without = args.azdrive.is_none();
    if let Some(test) = args.only.iter().find(|t| without && t.needs_azdrive()) {
        anyhow::bail!(
            "{}: its devices are the program azdrive: `cargo build -p azlin-drive-cli --features test-hooks`, and --azdrive PATH",
            test.name()
        );
    }
    let files = Files::new(&args.folder).map_err(fault)?;
    let began = Event::Began {
        seed: args.seed,
        rounds: args.rounds,
        kills: args.kills,
        second_kills: args.second_kills,
        system: std::env::consts::OS,
    };
    files.say(&began).map_err(fault)?;
    let mut suite = Suite::new("native");
    let wanted = |which: Which| args.only.is_empty() || args.only.contains(&which);
    let mut red = false;
    for (cluster, tests) in PLAN {
        if let Some(test) = tests.iter().find(|t| without && t.needs_azdrive()) {
            say!("not in this run: {}, which needs --azdrive", test.name());
            continue;
        }
        let tests = tests.iter().copied().filter(|which| wanted(*which));
        let tests: Vec<Which> = tests.collect();
        if tests.is_empty() {
            continue;
        }
        if red {
            for test in tests {
                suite.skip(test.name(), "a test before it was red");
            }
            continue;
        }
        let mut bench = Bench {
            files: &files,
            nodes: Nodes::start(cluster).await?,
            led_to: BTreeSet::new(),
        };
        let green =
            bench.locks(&mut suite, cluster).await && bench.tests(&mut suite, &tests, args).await;
        if !green {
            say!(
                "the environment stays for a look, with the logs of its nodes: `azctl dev down --wipe` deletes it. The run is in {}",
                args.folder.display()
            );
            dev::down(false).await?;
            red = true;
            continue;
        }
        bench.nodes.end().await?;
    }
    Ok(suite)
}

/// What every test works with.
pub struct Bench<'a> {
    pub files: &'a Files,
    pub nodes: Nodes,
    /// The chunks of earlier rounds to which a name leads. They stay named, since the test deletes nothing.
    pub led_to: BTreeSet<ChunkId>,
}

/// What a reader found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Looked {
    pub head: HeadIs,
    /// The number of the head was there, and its entry was not.
    pub entry_waits: bool,
    /// What it found for each pack, in the order in which they were asked for.
    pub packs: Vec<Outcome>,
    /// How long the reads took that had an answer.
    pub times: Times,
}

impl Bench<'_> {
    /// Says how the locks of the nodes stand, and whether the tests may count.
    async fn locks(&self, suite: &mut Suite, cluster: Cluster) -> bool {
        let name = format!("{}: every node runs behind its locks", cluster.name());
        suite
            .given(&name, || async {
                let seen = self.nodes.behind_their_locks()?;
                self.files.say(&Event::NodesOpen {
                    cluster,
                    nodes: &seen,
                })?;
                let closed = |(_, locks): &&(String, Locks)| matches!(locks, Locks::Closed { .. });
                match seen.iter().filter(closed).count() {
                    0 => Ok(Evidence::vacuous(
                        "this system has neither Landlock nor a filter of system calls",
                    )),
                    n => Evidence::looked(n, "nodes", format!("{seen:?}")),
                }
            })
            .await
    }

    /// Every round of `tests`. The answer is whether all of them were green; after a red one no other runs.
    async fn tests(&mut self, suite: &mut Suite, tests: &[Which], args: &Args) -> bool {
        for round in 1..=args.rounds {
            for test in tests
                .iter()
                .filter(|test| round <= test.rounds(args.rounds))
            {
                let started = Instant::now();
                let result = match test {
                    Which::APackGoesInAndComesBack => self.goes_in_and_comes_back(round).await,
                    Which::AWrongKeyGetsNothing => self.wrong_key(round).await,
                    Which::ANodeKilledInTheMiddleLosesNothingThatWasAcknowledged => {
                        let rules = kills::Rules::one_datacenter(args.kills);
                        kills::round(self, test.name(), round, args.seed, rules).await
                    }
                    Which::ASecondServerThatDiesTooEarlyCostsTimeAndNoData => {
                        second::round(self, test.name(), round, args.second_kills).await
                    }
                    Which::ThreeDatacentersGoOnWithoutOne => {
                        let rules = kills::Rules::THREE_DATACENTERS;
                        kills::round(self, test.name(), round, args.seed, rules).await
                    }
                    Which::AClusterGrowsFromTwoServersToFour => {
                        grow::round(self, test.name(), round).await
                    }
                    Which::OneDeviceSignsInAndSyncsAFolderOnARealNode => match &args.azdrive {
                        Some(program) => devices::round(self, program, round).await,
                        None => Err(NO_AZDRIVE.to_string()),
                    },
                    Which::ASecondPersonGetsTheFilesAndLosesThem => match &args.azdrive {
                        Some(program) => colleagues::round(self, program, round).await,
                        None => Err(NO_AZDRIVE.to_string()),
                    },
                    Which::ThePaperLocksTheOldDevicesOutAndWaits => match &args.azdrive {
                        Some(program) => lost::round(self, program, round).await,
                        None => Err(NO_AZDRIVE.to_string()),
                    },
                    Which::ASyncedFolderSurvivesKills => match &args.azdrive {
                        Some(program) => {
                            let kills = args.sync_kills;
                            device_kills::round(self, program, round, args.seed, kills).await
                        }
                        None => Err(NO_AZDRIVE.to_string()),
                    },
                };
                let written = self.files.ended(test.name(), round, started.elapsed());
                let result = result.and_then(|seen| written.map(|()| seen));
                let green = result.is_ok();
                suite.add_evidence(&format!("{} ({round})", test.name()), started, result);
                if !green {
                    return false;
                }
            }
        }
        true
    }

    /// Starts a killed node again and waits until it serves, behind its locks as before.
    ///
    /// # Errors
    /// It does not come, or stands open.
    pub async fn comes_back(&mut self, node: &str) -> Result<(), String> {
        let started = Instant::now();
        self.nodes.start_again(node)?;
        self.nodes.wait_open(node).await?;
        self.files.say(&Event::Back {
            node,
            after_ms: Millis::from_duration(started.elapsed()),
        })?;
        self.nodes.behind_their_locks().map(|_| ())
    }

    /// The nodes with their own addresses.
    fn known(&self) -> Result<Vec<KnownNode>, String> {
        let names = self.nodes.names();
        let known = names.iter().map(|name| {
            let door = self.nodes.door(name)?;
            Ok(KnownNode {
                id: door.node.clone(),
                address: door.address,
            })
        });
        known.collect()
    }

    /// The nodes as a client knows them that reaches only `only`. It knows the others at their fronts, which
    /// is where the signed map has them too, and no relay may stand there meanwhile.
    pub fn only(&self, only: &str) -> Result<Vec<KnownNode>, String> {
        let names = self.nodes.names();
        let known = names.iter().map(|name| {
            let door = self.nodes.door(name)?;
            let address = if name == only {
                door.address
            } else {
                self.nodes.front(name)?.address()
            };
            Ok(KnownNode {
                id: door.node.clone(),
                address,
            })
        });
        known.collect()
    }

    /// Runs one client to its end and passes what it was told to `hear`.
    pub async fn client(
        &self,
        name: &str,
        orders: &Orders,
        hear: impl FnMut(&Line) -> Result<(), String>,
    ) -> Result<End, String> {
        let client = Client::start(self.files.folder(), name, orders)?;
        self.to_the_end(name, client, orders, hear).await
    }

    /// Hears a client that runs already to its end, and writes down each line.
    pub async fn to_the_end(
        &self,
        name: &str,
        client: Client,
        orders: &Orders,
        hear: impl FnMut(&Line) -> Result<(), String>,
    ) -> Result<End, String> {
        let steps = u32::try_from(orders.steps.len().max(1)).unwrap_or(u32::MAX);
        let patience = orders.patience_secs.to_duration();
        let limit = patience.saturating_mul(steps).saturating_add(TO_END);
        self.hears(name, client, limit, hear).await
    }

    /// Hears a client to its end, which has to come within `limit`, and writes down each line.
    pub async fn hears(
        &self,
        name: &str,
        client: Client,
        limit: Duration,
        mut hear: impl FnMut(&Line) -> Result<(), String>,
    ) -> Result<End, String> {
        let hear_and_write = |line: &Line| {
            self.files.say(&Event::Told { client: name, line })?;
            hear(line)
        };
        let end = client.hear_to_the_end(limit, hear_and_write).await;
        if let Err(why) = &end {
            self.files.say(&Event::Wrong { client: name, why })?;
        }
        end
    }

    /// The orders of a client that speaks with the nodes at their own addresses. Its device begins as a copy of the one
    /// in the folder `computer`, as a member of the space.
    fn orders(
        &self,
        computer: &Path,
        folder: &str,
        space: SpaceId,
        steps: Vec<Step>,
    ) -> Result<Orders, String> {
        Ok(Orders {
            folder: self.files.device(folder)?,
            computer: computer.to_path_buf(),
            comes: Comes::AsAMember,
            nodes: self.known()?,
            space: space.to_string(),
            patience_secs: Secs::from_duration(PATIENCE),
            connect_ms: Millis::from_duration(CONNECT),
            attempts: None,
            steps,
        })
    }

    /// Reads the head and the packs of `ledger` with a client of its own and judges what comes. The files
    /// that are as they have to be are deleted; a wrong one stays for a look.
    pub async fn look(
        &self,
        name: &str,
        mut orders: Orders,
        packs: &[(u32, String, PathBuf)],
        ledger: &mut Ledger,
        up: Up,
    ) -> Result<Looked, String> {
        let mut steps = vec![Step::ReadHead];
        for (pack, id, _) in packs {
            steps.push(Step::Read {
                id: id.clone(),
                into: self.files.read(name, *pack),
            });
        }
        orders.steps = steps;
        let wrong = |why: String| {
            let said = self.files.say(&Event::Wrong {
                client: name,
                why: &why,
            });
            said.err().unwrap_or(why)
        };
        let mut told = Vec::new();
        let hear = |line: &Line| {
            told.push(line.told.clone());
            // a reader seals no pack, so no folder with copies is needed
            let heard = ledger.hear(&line.told, Path::new(""));
            heard.map_err(|why| why.to_string())
        };
        let end = self.client(name, &orders, hear).await?;
        let head = told.iter().find_map(Shown::of);
        let head = head.ok_or_else(|| wrong(format!("{name} could not read the head: {end:?}")))?;
        let is = ledger.judge_head(head, up);
        let is = is.map_err(|why| wrong(format!("{name}: {why}")))?;
        self.files.say(&Event::HeadFound {
            client: name,
            up,
            head,
        })?;
        let mut outcomes = Vec::new();
        for (pack, id, kept) in packs {
            let into = self.files.read(name, *pack);
            let found = found_of(&told, &end, id, kept, &into)?;
            let outcome = ledger.judge_pack(*pack, &found, up);
            let outcome = outcome.map_err(|why| wrong(format!("{name}: {why}")))?;
            self.files.say(&Event::PackFound {
                client: name,
                up,
                pack: *pack,
                found: &found,
                outcome,
            })?;
            if found == Found::Same {
                std::fs::remove_file(&into).map_err(|e| format!("{}: {e}", into.display()))?;
            }
            outcomes.push(outcome);
        }
        let mut times = Times::default();
        let all_ways = orders.nodes == self.known()?;
        for read in reads(&told).map_err(|why| wrong(format!("{name}: {why}")))? {
            let enough = match read.what {
                None => ledger.has_the_head(up),
                Some(id) => {
                    let pack = packs.iter().find(|(_, known, _)| known == id);
                    pack.is_some_and(|(pack, ..)| ledger.has_the_pack(*pack, up))
                }
            };
            let kind = ReadKind::of(read.number, enough);
            times.add(up, kind, all_ways, read.took);
            let judged = in_time(kind, orders.patience_secs.to_duration(), read.took);
            judged.map_err(|why| wrong(format!("{name}: {why}")))?;
        }
        Ok(Looked {
            head: is,
            entry_waits: matches!(head, Shown::Unread { .. }),
            packs: outcomes,
            times,
        })
    }

    /// The first test.
    async fn goes_in_and_comes_back(&self, round: u32) -> Result<Evidence, String> {
        let name = format!("pack-{round}");
        let person = Person::arrives(self, &name).await?;
        let kept = self.files.kept(&name)?;
        let mut ledger = Ledger::default();
        let store = Step::Store {
            pack: round,
            bytes: PACK,
            kept: kept_at(&kept, round),
            pause: Pause::Nowhere,
        };
        let head = Step::MoveHead {
            mark: round,
            names: Names::WhatWasStored,
        };
        let device = format!("{name}-writer");
        let writes = format!("{name}-writes");
        let orders = self.orders(&person.writer, &device, person.space, vec![store, head])?;
        let mut hear = |line: &Line| {
            let heard = ledger.hear(&line.told, &kept);
            heard.map_err(|why| why.to_string())
        };
        all_done(&writes, &self.client(&writes, &orders, &mut hear).await?)?;

        // a head that names a pack without having stored it would lead every reader to nothing
        let head = Step::MoveHead {
            mark: round.wrapping_add(1),
            names: Names::AndOneThatNobodyStored { pack: NEVER_SENT },
        };
        let lacks = format!("{name}-lacks");
        let orders = self.orders(&person.writer, &device, person.space, vec![head])?;
        match self.client(&lacks, &orders, &mut hear).await? {
            End::GaveUp(why) if why.kind == FailureKind::Lacks => {}
            other => {
                return Err(format!(
                    "{lacks} asked for a head whose pack nobody has stored: {other:?}"
                ));
            }
        }

        // another device, another process, and nothing in common with the first one but the space
        let reads = format!("{name}-reads");
        let orders = self.orders(&person.reader, &reads, person.space, vec![])?;
        let packs = ledger.packs();
        let found = self
            .look(&reads, orders, &packs, &mut ledger, Up::All)
            .await?;
        if found.packs != [Outcome::Kept] || ledger.moves() != 1 {
            return Err(format!(
                "one pack was stored and one head moved, and the storage has: {found:?}, {} moves of the head",
                ledger.moves()
            ));
        }
        let bytes = std::fs::metadata(kept_at(&kept, round)).map_err(|e| e.to_string())?;
        let bytes = usize::try_from(bytes.len()).map_err(|e| e.to_string())?;
        Evidence::looked(bytes, "bytes", "one pack and the head came back the same")
    }

    /// The third test. Each wrong thing is tried beside the right one: without that, a node that refuses
    /// everybody would pass.
    async fn wrong_key(&self, round: u32) -> Result<Evidence, String> {
        let name = format!("key-{round}");
        let right = Person::arrives(self, &name).await?;
        let stranger = Person::arrives(self, &format!("{name}-stranger")).await?;
        let (space, kept) = (right.space, self.files.kept(&name)?);
        let mut ledger = Ledger::default();
        let store = |pack: u32| Step::Store {
            pack,
            bytes: PACK,
            kept: kept_at(&kept, pack),
            pause: Pause::Nowhere,
        };
        let writes = format!("{name}-right");
        let moves = |mark: u32| Step::MoveHead {
            mark,
            names: Names::WhatWasStored,
        };
        let orders = self.orders(&right.writer, &writes, space, vec![store(0), moves(0)])?;
        let hear = |line: &Line| {
            ledger
                .hear(&line.told, &kept)
                .map_err(|why| why.to_string())
        };
        all_done(&writes, &self.client(&writes, &orders, hear).await?)?;
        let packs = ledger.packs();
        let (_, id, _) = packs.first().ok_or("the client sealed no pack")?;

        self.other_node(&name, &right, id).await?;

        // the space of somebody else is as if it were not there: whoever asks does not even learn that it exists
        let not_there = FailureKind::Refused("not_found".to_string());
        let turned_away = FailureKind::TurnedAway("forbidden".to_string());
        let cases = [
            ("stranger", &stranger.reader, Shows::ItsOwn, not_there),
            (
                "other-key",
                &right.reader,
                Shows::AnotherKey,
                turned_away.clone(),
            ),
            (
                "other-connection",
                &right.reader,
                Shows::AnotherConnection,
                turned_away.clone(),
            ),
            (
                "other-storage",
                &right.reader,
                Shows::AnotherStorage,
                turned_away,
            ),
        ];
        let mut refused = 0;
        for (number, (case, computer, shows, expected)) in (1..).zip(&cases) {
            // each in a process of its own, since a refusal ends it
            let into = self.files.read(&format!("{name}-{case}"), 0);
            let steps = [
                ("head", Step::ReadHead),
                (
                    "read",
                    Step::Read {
                        id: id.clone(),
                        into: into.clone(),
                    },
                ),
                ("store", store(number)),
                ("move", moves(number)),
            ];
            for (what, step) in steps {
                let client = format!("{name}-{case}-{what}");
                let mut orders = self.orders(computer, &client, space, vec![step])?;
                orders.comes = Comes::AsAStranger(*shows);
                let mut told = Vec::new();
                let end = self
                    .client(&client, &orders, |line| {
                        told.push(line.told.clone());
                        ledger
                            .hear(&line.told, &kept)
                            .map_err(|why| why.to_string())
                    })
                    .await?;
                match &end {
                    End::GaveUp(why) if why.kind == *expected => refused += 1,
                    other => {
                        return Err(format!("{client}: {other:?}, and it must be {expected:?}"));
                    }
                }
                if let Some(got) = told.iter().find(|told| is_an_answer(told)) {
                    return Err(format!("{client} was refused and still got {got:?}"));
                }
            }
            if crate::ctl::look::present(&into).map_err(|e| format!("{e:#}"))? {
                return Err(format!("{name}-{case} has bytes of the pack"));
            }
        }
        // and none of it has left a trace: the pack of the right device is there, theirs are not, and the
        // head is where it was
        let reads = format!("{name}-reads");
        let orders = self.orders(&right.reader, &reads, space, vec![])?;
        let packs = ledger.packs();
        let found = self
            .look(&reads, orders, &packs, &mut ledger, Up::All)
            .await?;
        let mut expected = vec![Outcome::NotThere; packs.len()];
        expected[0] = Outcome::Kept;
        if found.packs != expected || ledger.moves() != 1 {
            return Err(format!(
                "after the refusals: {found:?} instead of {expected:?}, {} moves of the head instead of 1",
                ledger.moves()
            ));
        }
        Evidence::looked(
            refused,
            "refusals",
            "nothing went to another node, and nothing was given or taken",
        )
    }

    /// A node with another key than the client knows gets nothing from it, not even the credential. Somebody has turned
    /// the addresses of the servers round, so at each of them another one answers. How much the client says is counted at
    /// the relays: a right node hears more than the length of the credential, and these hear less. Each attempt has a
    /// handshake of a few KB, so there is only one.
    async fn other_node(&self, name: &str, right: &Person, pack: &str) -> Result<(), String> {
        let credential = right.reader.join(computer::CREDENTIAL);
        let credential = std::fs::metadata(&credential)
            .map_err(|e| format!("{}: {e}", credential.display()))?
            .len();
        let ask = |case: &'static str, lines: Lines| async move {
            let client = format!("{name}-{case}");
            let read = Step::Read {
                id: pack.to_string(),
                into: self.files.read(&client, 0),
            };
            let mut orders = self.orders(&right.reader, &client, right.space, vec![read])?;
            orders.attempts = Some(1);
            // it knows the servers from its map, and nobody tells it another way
            orders.nodes = Vec::new();
            let mut answered = false;
            let hear = |line: &Line| {
                answered |= is_an_answer(&line.told);
                Ok(())
            };
            let end = self.client(&client, &orders, hear).await?;
            Ok::<(End, bool, u64), String>((end, answered, lines.most_heard()))
        };
        let (end, answered, heard) = ask("right-node", Lines::to(&self.nodes)?).await?;
        if end != End::Done || !answered || heard < credential {
            return Err(format!(
                "a client that knows the nodes: {end:?}, answered: {answered}, one node heard {heard} bytes, and the credential alone has {credential}"
            ));
        }
        let (end, answered, heard) = ask("other-node", Lines::crossed(&self.nodes)?).await?;
        let kind = match &end {
            End::GaveUp(why) => Some(&why.kind),
            End::Done => None,
        };
        if kind != Some(&FailureKind::OtherNode) || answered || heard >= credential {
            return Err(format!(
                "nodes with other keys: {end:?}, one of them heard {heard} bytes, and the credential has {credential}"
            ));
        }
        Ok(())
    }
}

/// Whether a client got something from the storage with this line.
fn is_an_answer(told: &Told) -> bool {
    match told {
        Told::Stored { .. }
        | Told::Committed { .. }
        | Told::HeadMoved { .. }
        | Told::HeadIs { .. }
        | Told::HeadUnread { .. }
        | Told::EntryDamaged { .. }
        | Told::Read { .. }
        | Told::NotThere { .. } => true,
        Told::AccountOpen { .. }
        | Told::Sealed { .. }
        | Told::HeadAsked { .. }
        | Told::HeadNotNow { .. }
        | Told::NotNow { .. }
        | Told::Took { .. }
        | Told::ReadUnclear { .. }
        | Told::TriesAgain { .. }
        | Told::GaveUp { .. } => false,
    }
}

/// One read that a client had an answer for.
struct ReadOf<'a> {
    /// Its number among the reads of the client, from 0.
    number: usize,
    /// The id of a pack; none for the head.
    what: Option<&'a str>,
    took: Duration,
}

/// The reads of a client in the lines that it has said, each with its time in the line after it.
///
/// # Errors
/// An answer has no time, or a time no answer: then the limits would judge nothing, a fault of the test.
fn reads(told: &[Told]) -> Result<Vec<ReadOf<'_>>, String> {
    let mut reads = Vec::new();
    let mut number = 0;
    let mut answered = None;
    for told in told {
        if let Some(what) = answered.take() {
            let Told::Took { after_ms } = told else {
                return Err(format!("the read {number} has no time, but {told:?}"));
            };
            let took = after_ms.to_duration();
            reads.push(ReadOf { number, what, took });
            number += 1;
            continue;
        }
        match told {
            Told::HeadIs { .. } => answered = Some(None),
            // that there is no such pack is an answer like the bytes
            Told::Read { id } | Told::NotThere { id } => answered = Some(Some(id.as_str())),
            Told::HeadUnread { .. } | Told::HeadNotNow { .. } | Told::NotNow { .. } => number += 1,
            Told::Took { after_ms } => {
                let ms = after_ms.get();
                return Err(format!("a time of {ms} ms has no answer before it"));
            }
            Told::AccountOpen { .. }
            | Told::Sealed { .. }
            | Told::Stored { .. }
            | Told::Committed { .. }
            | Told::HeadAsked { .. }
            | Told::HeadMoved { .. }
            | Told::EntryDamaged { .. }
            | Told::ReadUnclear { .. }
            | Told::TriesAgain { .. }
            | Told::GaveUp { .. } => {}
        }
    }
    match answered {
        None => Ok(reads),
        Some(_) => Err(format!("the read {number}, the last one, has no time")),
    }
}

/// By which limit of time a read is judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadKind {
    /// The first one of a new client: with it goes the first connection.
    First,
    Later,
    /// The nodes that run have fewer than four pieces, or do not know the commit. The answer may come late.
    MayWait,
}

impl ReadKind {
    /// `number` counts the reads of one client from 0; `enough`: the nodes that run have enough pieces.
    fn of(number: usize, enough: bool) -> ReadKind {
        match (enough, number) {
            (false, _) => ReadKind::MayWait,
            (true, 0) => ReadKind::First,
            (true, _) => ReadKind::Later,
        }
    }

    /// The longest time until the answer. Every kind has one.
    fn limit(self, patience: Duration) -> Duration {
        match self {
            ReadKind::First => FIRST_AT_ONCE,
            ReadKind::Later => AT_ONCE,
            // the last try begins within the patience of the client
            ReadKind::MayWait => patience.saturating_add(FIRST_AT_ONCE),
        }
    }
}

/// # Errors
/// The answer to a read came later than [`ReadKind::limit`] allows.
fn in_time(kind: ReadKind, patience: Duration, took: Duration) -> Result<(), String> {
    let limit = kind.limit(patience);
    if took <= limit {
        return Ok(());
    }
    Err(format!(
        "SLOW: a read ({kind:?}) took {} ms and not at most {} s ({})",
        took.as_millis(),
        limit.as_secs(),
        round::busy()
    ))
}

/// # Errors
/// The client gave up one of its steps.
fn all_done(name: &str, end: &End) -> Result<(), String> {
    match end {
        End::Done => Ok(()),
        End::GaveUp(why) => Err(format!("{name} gave up: {why:?}")),
    }
}

/// What a reader found for one pack: the bytes in its file, or what it was told instead.
fn found_of(
    told: &[Told],
    end: &End,
    pack: &str,
    kept: &Path,
    into: &Path,
) -> Result<Found, String> {
    for told in told {
        match told {
            Told::Read { id } if id == pack => return Found::compare(kept, into),
            Told::NotThere { id } if id == pack => return Ok(Found::NotThere),
            Told::NotNow { id, why } if id == pack => {
                return Ok(Found::Unreadable(format!("{why:?}")));
            }
            _ => {}
        }
    }
    Ok(Found::Unreadable(format!("{end:?}")))
}

#[cfg(test)]
#[path = "native_e2e/reads_tests.rs"]
mod reads_tests;

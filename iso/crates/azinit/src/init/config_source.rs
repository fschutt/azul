//! node.toml, looked for until it is found (REVIEW28 B7-5; ARCH28 RF33 stage 4). The boot looked for
//! it once, at its first moment, on the first volume labelled `AZLINESP`: a medium that enumerates
//! late (the iDRAC virtual-media FAT disk of the first server is a USB disk), an ESP whose mount
//! timed out once, or two volumes of which the first holds no file ended in a node that waited for
//! an operator with a console. [`ConfigSource`] is the reconciler that keeps looking.
//!
//! One tick is one look:
//!
//! 1. The disks (fw_cfg, then every volume labelled `AZLINESP`, [`config::local`], a job of the disk
//!    worker). For the first [`LOCAL_ONLY`] looks nothing else is tried: a medium that comes in
//!    within a few seconds is found before the network is touched.
//! 2. Then the network path: DHCP on the interfaces (once, and again every [`NET_AGAIN`] while
//!    nothing is found, which is what keeps its lease), and the cloud's metadata service.
//!
//! It settles when node.toml is found, wherever, and [`ConfigSource::take`] hands it over. A node.toml
//! that does not parse is looked at again for [`UNPARSEABLE_FOR`]: a file that is being written
//! (a stick the operator is copying it to, a FAT write that was not atomic) is caught half done by
//! a look at 1 Hz, and settling on it ended the boot without s3d until a reboot (X-DELTA-NODE-INIT-7).
//! One that stays the same that long is the operator's wrong file: it is found as it is (logship
//! reads what it can of it and reports), and fixing it is a new file, not a retry.

use std::time::{Duration, Instant};

use azlin_proto::node_toml::NodeToml;

use super::config::{self, Looked, Source};
use super::net;
use super::reconcile::{Once, Progress, Reconcile};
use super::sys::{Bounded, Refusal};
use super::worker::worker;
use crate::{initlog, initwarn};

/// What the reconciler waits for, as the log says it.
const WAITING: &str = "node.toml (on a disk, or from the metadata service)";

/// The looks at the disks alone, before the network path begins.
pub const LOCAL_ONLY: u32 = 5;
/// How long after the network path was brought up it is brought up again while nothing is found:
/// what keeps a lease, 30 minutes.
pub const NET_AGAIN: Duration = Duration::from_secs(30 * 60);
/// The same while the network path got no lease at all: a DHCP server or a switch port that was
/// ready only after the first try is found a minute later, not at minute 30 (X-DELTA-NODE-INIT-22).
pub const NET_RETRY: Duration = Duration::from_secs(60);
/// How long the boot waits for one look at the disks (the look goes on after that).
const LOCAL_LIMIT: Duration = Duration::from_secs(120);
/// How long a node.toml that does not parse must stay the same, look after look, before it is taken
/// as it is: a copy that is still being written changes (or is complete) within seconds.
pub const UNPARSEABLE_FOR: Duration = Duration::from_secs(30);

/// The network the metadata path brought up.
#[derive(Debug, Default, Clone)]
pub struct NetUp {
    /// The resolvers the leases gave.
    pub resolvers: Vec<String>,
    /// The DHCP leases, so they renew too.
    pub leases: Vec<(String, net::Lease)>,
}

/// node.toml, found.
#[derive(Debug)]
pub struct Found {
    /// Where it came from. It decides whether s3d's node.toml changes can be stored.
    pub source: Source,
    /// The text as it came, even when it does not parse.
    pub text: String,
    /// The network the metadata service needed, when node.toml came from it. None: node.toml's own
    /// network is yet to be configured.
    pub net: Option<NetUp>,
}

/// Where node.toml is looked for: the real ones ([`RealSources`]), a fake in the tests.
pub trait Sources {
    /// fw_cfg and the volumes labelled `AZLINESP`.
    fn local(&mut self) -> Looked;
    /// DHCP on the interfaces: the network the metadata path needs.
    fn network(&mut self) -> NetUp;
    /// Puts the resolvers of `up` back in `/etc/resolv.conf`: a later `network()` that got no lease
    /// wrote the public defaults over the ones a lease had given.
    fn restore_resolvers(&mut self, up: &NetUp);
    /// The cloud's metadata service (the network is up).
    fn metadata(&mut self) -> Option<(Source, String)>;
}

/// The reconciler that finds node.toml.
pub struct ConfigSource<S> {
    sources: S,
    /// The looks at the disks made so far.
    looks: u32,
    /// The network the metadata path brought up, and when.
    net: Option<(NetUp, Instant)>,
    found: Option<Found>,
    /// A node.toml that does not parse, and since when the looks have seen exactly this text.
    unparseable: Option<(String, Instant)>,
    /// What the looks saw on the way, said once.
    once: Once,
}

impl<S: Sources> ConfigSource<S> {
    /// A reconciler that looks in `sources`.
    pub fn new(sources: S) -> ConfigSource<S> {
        ConfigSource {
            sources,
            looks: 0,
            net: None,
            found: None,
            unparseable: None,
            once: Once::default(),
        }
    }

    /// Whether the text a look found is taken now: one that parses is; one that does not is looked
    /// at again until the looks have seen exactly this text for [`UNPARSEABLE_FOR`].
    fn takes(&mut self, source: Source, text: &str, now: Instant) -> bool {
        let why = match NodeToml::parse(text) {
            Ok(_) => {
                self.unparseable = None;
                return true;
            }
            Err(why) => why,
        };
        let since = match &self.unparseable {
            Some((seen, at)) if seen == text => *at,
            _ => {
                self.unparseable = Some((text.to_string(), now));
                now
            }
        };
        if now.saturating_duration_since(since) >= UNPARSEABLE_FOR {
            initwarn!("node.toml from {source:?} does not parse ({why}) and has not changed for {} s: taken as it is", UNPARSEABLE_FOR.as_secs());
            return true;
        }
        self.say_once(
            &format!(
                "node.toml from {source:?} does not parse yet ({why}): looked at again for {} s before it is taken as it is",
                UNPARSEABLE_FOR.as_secs()
            ),
            now,
        );
        false
    }

    /// node.toml once it was found.
    pub fn take(&mut self) -> Option<Found> {
        self.found.take()
    }

    fn say_once(&mut self, text: &str, now: Instant) {
        if self.once.fresh(text, now) {
            initwarn!("{text}");
        }
    }

    /// One look, at `now`.
    fn tick_at(&mut self, now: Instant) -> Progress {
        if self.found.is_some() {
            return Progress::Settled;
        }
        self.looks = self.looks.saturating_add(1);
        match self.sources.local() {
            Looked::Found(source, text) => {
                if self.takes(source, &text, now) {
                    self.found = Some(Found {
                        source,
                        text,
                        net: None,
                    });
                    return Progress::Settled;
                }
                return Progress::Waiting(WAITING);
            }
            Looked::Nothing(notes) => {
                for note in notes {
                    self.say_once(&note, now);
                }
            }
            Looked::Unavailable(why) => self.say_once(&why, now),
        }
        if self.looks <= LOCAL_ONLY {
            return Progress::Waiting(WAITING);
        }
        // the network path again: every NET_AGAIN while a lease is held (it keeps the lease), every
        // NET_RETRY while there is none
        let net_due = self.net.as_ref().is_none_or(|(up, at)| {
            let every = if up.leases.is_empty() {
                NET_RETRY
            } else {
                NET_AGAIN
            };
            now.saturating_duration_since(*at) >= every
        });
        if net_due {
            let redo = self.sources.network();
            let up = match self.net.take() {
                // the redo got no lease where one was held: the held lease stays (its address was
                // never taken off), with its resolvers - `configure` had written the public defaults
                // over them - and is not dropped from the renewal
                Some((held, _)) if redo.leases.is_empty() && !held.leases.is_empty() => {
                    self.sources.restore_resolvers(&held);
                    held
                }
                _ => redo,
            };
            self.net = Some((up, now));
        }
        if let Some((source, text)) = self.sources.metadata() {
            if self.takes(source, &text, now) {
                let net = self.net.take().map(|(n, _)| n);
                self.found = Some(Found { source, text, net });
                return Progress::Settled;
            }
        }
        Progress::Waiting(WAITING)
    }
}

impl<S: Sources> Reconcile<()> for ConfigSource<S> {
    fn name(&self) -> &'static str {
        "node.toml"
    }

    fn tick(&mut self, _: &mut ()) -> Progress {
        self.tick_at(Instant::now())
    }
}

/// This machine's disks, network and metadata service.
#[derive(Default)]
pub struct RealSources;

impl Sources for RealSources {
    fn local(&mut self) -> Looked {
        match worker().ask("the look for node.toml", LOCAL_LIMIT, config::local) {
            Bounded::Done(looked) => looked,
            Bounded::TimedOut => Looked::Unavailable(format!(
                "the look for node.toml has not finished within {} s (a dying disk?); it goes on",
                LOCAL_LIMIT.as_secs()
            )),
            Bounded::Refused(Refusal::Busy) => Looked::Unavailable(match worker().busy_with() {
                Some((doing, _)) => {
                    format!("the look for node.toml waits: the disk worker is busy with {doing}")
                }
                None => "the look for node.toml waits: the disk worker is busy".to_string(),
            }),
            Bounded::Refused(why) => {
                Looked::Unavailable(format!("the look for node.toml was not made: {why}"))
            }
        }
    }

    fn network(&mut self) -> NetUp {
        initlog!("no node.toml on a disk yet; trying DHCP and the metadata service");
        let configured = net::configure(&[], &[]);
        NetUp {
            resolvers: configured.resolvers,
            leases: configured.leases,
        }
    }

    fn restore_resolvers(&mut self, up: &NetUp) {
        net::write_resolv_conf(&up.resolvers);
    }

    fn metadata(&mut self) -> Option<(Source, String)> {
        config::metadata()
    }
}

#[cfg(test)]
mod tests {
    use super::super::reconcile::{until_settled, Pace};
    use super::*;
    use std::collections::VecDeque;

    /// Sources that answer from a script, and count what was asked.
    #[derive(Default)]
    struct Fake {
        locals: VecDeque<Looked>,
        metadatas: VecDeque<Option<(Source, String)>>,
        local_calls: u32,
        network_calls: u32,
        metadata_calls: u32,
        /// The network path gets a lease (the tests of the retry give it none, or take it away).
        leased: bool,
        /// The resolvers `restore_resolvers` was asked to put back, in order.
        restored: Vec<Vec<String>>,
    }

    /// A lease as the network path takes it.
    fn a_lease() -> (String, net::Lease) {
        (
            "eth0".into(),
            net::Lease {
                addr: std::net::Ipv4Addr::new(203, 0, 113, 10),
                mask: std::net::Ipv4Addr::new(255, 255, 255, 0),
                router: Some(std::net::Ipv4Addr::new(203, 0, 113, 1)),
                dns: vec![std::net::Ipv4Addr::new(203, 0, 113, 53)],
                server: Some(std::net::Ipv4Addr::new(203, 0, 113, 1)),
                lease: azlin_proto::units::Secs::new(3600),
            },
        )
    }

    impl Sources for Fake {
        fn local(&mut self) -> Looked {
            self.local_calls += 1;
            self.locals
                .pop_front()
                .unwrap_or(Looked::Nothing(Vec::new()))
        }
        fn network(&mut self) -> NetUp {
            self.network_calls += 1;
            NetUp {
                resolvers: vec!["192.0.2.53".into()],
                leases: if self.leased {
                    vec![a_lease()]
                } else {
                    Vec::new()
                },
            }
        }
        fn restore_resolvers(&mut self, up: &NetUp) {
            self.restored.push(up.resolvers.clone());
        }
        fn metadata(&mut self) -> Option<(Source, String)> {
            self.metadata_calls += 1;
            self.metadatas.pop_front().flatten()
        }
    }

    /// A node.toml that parses (the smallest: the seed of bytes 1..=32 and a token).
    fn valid(node_id: u32) -> String {
        format!(
            "node_id = {node_id}\nseed = \"base64:AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=\"\ncontrol_token = \"t\"\n"
        )
    }

    const QUICK: Pace = Pace {
        window: Duration::from_secs(120),
        quick: Duration::from_millis(1),
        steady: Duration::from_millis(1),
    };

    fn nothing() -> Looked {
        Looked::Nothing(Vec::new())
    }

    /// The boot's run of the reconciler; it gives up after 50 ticks, so a reconciler that never
    /// finds fails the test instead of hanging it.
    fn run(source: &mut ConfigSource<Fake>) -> Result<(), ()> {
        let mut waits = 0;
        until_settled(source, &mut (), QUICK, |_| {
            waits += 1;
            if waits > 50 {
                Err(())
            } else {
                Ok(())
            }
        })
    }

    /// B7-5 (RF33 acceptance `a_late_node_toml_is_found`): the medium with node.toml enumerates after
    /// init started - the first three looks find nothing - and the fourth finds it. Driven through
    /// `until_settled`, the function the boot calls. On the old code the one look was the only one.
    #[test]
    fn a_late_node_toml_is_found() {
        let fake = Fake {
            locals: VecDeque::from([
                nothing(),
                nothing(),
                nothing(),
                Looked::Found(Source::Esp, valid(7)),
            ]),
            ..Fake::default()
        };
        let mut source = ConfigSource::new(fake);
        assert_eq!(run(&mut source), Ok(()));
        let found = source.take().expect("node.toml was found");
        assert_eq!(found.source, Source::Esp);
        assert_eq!(found.text, valid(7));
        assert!(found.net.is_none(), "node.toml's own network is configured");
        assert_eq!(source.sources.local_calls, 4, "one look per tick");
        assert_eq!(
            source.sources.network_calls, 0,
            "no DHCP for a medium that came in a few seconds"
        );
        assert_eq!(source.sources.metadata_calls, 0);
    }

    /// The network path begins after [`LOCAL_ONLY`] looks at the disks, DHCP once, and again every
    /// [`NET_AGAIN`] (it is what keeps the lease while nothing is found); the metadata service is
    /// asked at every look from then on.
    #[test]
    fn the_network_path_begins_after_five_looks_and_dhcp_comes_back_every_half_hour() {
        let t0 = Instant::now();
        let mut source = ConfigSource::new(Fake {
            leased: true,
            ..Fake::default()
        });
        for i in 0..LOCAL_ONLY {
            let p = source.tick_at(t0 + Duration::from_secs(u64::from(i)));
            assert_eq!(p, Progress::Waiting(WAITING));
        }
        assert_eq!(
            (source.sources.network_calls, source.sources.metadata_calls),
            (0, 0)
        );
        assert_eq!(
            source.tick_at(t0 + Duration::from_secs(6)),
            Progress::Waiting(WAITING)
        );
        assert_eq!(
            (source.sources.network_calls, source.sources.metadata_calls),
            (1, 1)
        );
        source.tick_at(t0 + Duration::from_secs(7));
        assert_eq!(
            (source.sources.network_calls, source.sources.metadata_calls),
            (1, 2),
            "DHCP once, the metadata service every look"
        );
        source.tick_at(t0 + Duration::from_secs(6) + NET_AGAIN);
        assert_eq!(source.sources.network_calls, 2, "the lease is kept");
    }

    /// X-DELTA-NODE-INIT-22: the network path was redone every 30 minutes whether or not it got a
    /// lease. A DHCP server or a switch port that was ready only after the first try was found at
    /// minute 30 (and the node dark until then); with no lease the path comes back every minute,
    /// and once a lease is held, every half hour as before.
    #[test]
    fn x_delta_node_init_22_the_network_path_comes_back_every_minute_while_it_has_no_lease() {
        let t0 = Instant::now();
        let mut source = ConfigSource::new(Fake::default());
        // (the network path begins at the look after LOCAL_ONLY, the sixth: at t0 + 5 s)
        let first = t0 + Duration::from_secs(u64::from(LOCAL_ONLY));
        for i in 0..=u64::from(LOCAL_ONLY) {
            source.tick_at(t0 + Duration::from_secs(i));
        }
        assert_eq!(source.sources.network_calls, 1);
        source.tick_at(first + NET_RETRY - Duration::from_secs(1));
        assert_eq!(source.sources.network_calls, 1, "not before the minute");
        source.tick_at(first + NET_RETRY);
        assert_eq!(source.sources.network_calls, 2, "a minute with no lease");
        source.tick_at(first + 2 * NET_RETRY);
        assert_eq!(source.sources.network_calls, 3);
        // the server is ready now: a lease is held, and it is renewed on the half hour
        source.sources.leased = true;
        source.tick_at(first + 3 * NET_RETRY);
        assert_eq!(source.sources.network_calls, 4);
        source.tick_at(first + 3 * NET_RETRY + NET_RETRY);
        assert_eq!(
            source.sources.network_calls, 4,
            "a held lease waits the half hour"
        );
        source.tick_at(first + 3 * NET_RETRY + NET_AGAIN);
        assert_eq!(source.sources.network_calls, 5);
    }

    /// X-DELTA-NODE-INIT-22: a redo that got no lease replaced the NetUp that held a good one: the
    /// lease was dropped from the renewal, and `configure` had already written the public defaults
    /// over the lease's resolvers. The held lease stays, and its resolvers are put back.
    #[test]
    fn x_delta_node_init_22_a_failed_redo_keeps_the_lease_that_was_held() {
        let t0 = Instant::now();
        let fake = Fake {
            leased: true,
            metadatas: VecDeque::from([None, None, Some((Source::Metadata, valid(3)))]),
            ..Fake::default()
        };
        let mut source = ConfigSource::new(fake);
        // (the network path begins at the look after LOCAL_ONLY, the sixth: at t0 + 5 s)
        let first = t0 + Duration::from_secs(u64::from(LOCAL_ONLY));
        for i in 0..=u64::from(LOCAL_ONLY) {
            source.tick_at(t0 + Duration::from_secs(i));
        }
        assert_eq!(source.sources.network_calls, 1);
        // the half hour: the redo gets no lease this time
        source.sources.leased = false;
        let p = source.tick_at(first + NET_AGAIN);
        assert_eq!(p, Progress::Waiting(WAITING));
        assert_eq!(source.sources.network_calls, 2);
        assert_eq!(source.sources.restored, [vec!["192.0.2.53".to_string()]]);
        // the metadata service answers at the next look: the network it comes with is the held lease
        let p = source.tick_at(first + NET_AGAIN + Duration::from_secs(1));
        assert_eq!(p, Progress::Settled);
        let found = source.take().expect("found");
        assert_eq!(found.source, Source::Metadata);
        let up = found.net.expect("the network it needed");
        assert_eq!(up.leases.len(), 1, "the lease that worked is still held");
        assert_eq!(up.resolvers, ["192.0.2.53"]);
        // a redo that gets a lease replaces it, and nothing is put back
        let mut source = ConfigSource::new(Fake {
            leased: true,
            ..Fake::default()
        });
        for i in 0..=u64::from(LOCAL_ONLY) {
            source.tick_at(t0 + Duration::from_secs(i));
        }
        source.tick_at(first + NET_AGAIN);
        assert_eq!(source.sources.network_calls, 2);
        assert!(source.sources.restored.is_empty());
    }

    /// node.toml from the metadata service comes with the network it needed, so init does not
    /// configure the interfaces a second time; one from a disk found after the network path began
    /// does not (its own `[[net]]` is configured).
    #[test]
    fn node_toml_from_the_metadata_service_brings_its_network_and_one_from_a_disk_does_not() {
        let t0 = Instant::now();
        let fake = Fake {
            metadatas: VecDeque::from([None, Some((Source::Metadata, valid(3)))]),
            ..Fake::default()
        };
        let mut source = ConfigSource::new(fake);
        let mut p = Progress::Waiting(WAITING);
        for i in 0..8 {
            if p.is_settled() {
                break;
            }
            p = source.tick_at(t0 + Duration::from_secs(i));
        }
        assert_eq!(p, Progress::Settled);
        let found = source.take().expect("found");
        assert_eq!(found.source, Source::Metadata);
        assert_eq!(
            found.net.expect("the network it needed").resolvers,
            ["192.0.2.53"]
        );

        let fake = Fake {
            locals: VecDeque::from([
                nothing(),
                nothing(),
                nothing(),
                nothing(),
                nothing(),
                nothing(),
                Looked::Found(Source::Esp, valid(3)),
            ]),
            ..Fake::default()
        };
        let mut source = ConfigSource::new(fake);
        for i in 0..7 {
            source.tick_at(t0 + Duration::from_secs(i));
        }
        assert_eq!(
            source.sources.network_calls, 1,
            "the network path had begun"
        );
        let found = source.take().expect("found on the seventh look");
        assert_eq!(found.source, Source::Esp);
        assert!(found.net.is_none());
    }

    /// A look that could not be made (the disk worker is busy, the look has not finished) is a wait,
    /// not a failure and not "no node.toml here": the next look goes on, and the text is said once.
    #[test]
    fn a_look_that_could_not_be_made_is_waited_for() {
        let t0 = Instant::now();
        let fake = Fake {
            locals: VecDeque::from([
                Looked::Unavailable("the disk worker is busy".into()),
                Looked::Unavailable("the disk worker is busy".into()),
                Looked::Found(Source::FwCfg, valid(1)),
            ]),
            ..Fake::default()
        };
        let mut source = ConfigSource::new(fake);
        assert_eq!(source.tick_at(t0), Progress::Waiting(WAITING));
        assert_eq!(
            source.tick_at(t0 + Duration::from_secs(1)),
            Progress::Waiting(WAITING)
        );
        assert!(
            !source
                .once
                .fresh("the disk worker is busy", t0 + Duration::from_secs(2)),
            "said once"
        );
        assert_eq!(
            source.tick_at(t0 + Duration::from_secs(3)),
            Progress::Settled
        );
        // settled stays settled until the file is taken, and no look is made meanwhile
        assert_eq!(
            source.tick_at(t0 + Duration::from_secs(4)),
            Progress::Settled
        );
        assert_eq!(source.sources.local_calls, 3);
        assert_eq!(source.take().map(|f| f.source), Some(Source::FwCfg));
    }
    /// X-DELTA-NODE-INIT-7: the look settled on any non-blank text, so a node.toml caught half
    /// written (a stick the operator is copying it to, read at 1 Hz from t=0; a FAT write is not
    /// atomic) ended the boot without s3d until a reboot. A file that does not parse is looked at
    /// again; the same look finding it complete takes it.
    #[test]
    fn x_delta_node_init_7_a_node_toml_caught_half_written_is_looked_at_again() {
        let t0 = Instant::now();
        let whole = valid(7);
        let half = whole.get(..whole.len() - 20).expect("a prefix").to_string();
        assert!(NodeToml::parse(&half).is_err(), "the premise: a cut file");
        let fake = Fake {
            locals: VecDeque::from([
                Looked::Found(Source::Esp, half.clone()),
                Looked::Found(Source::Esp, half[..half.len() / 2].to_string()),
                Looked::Found(Source::Esp, whole.clone()),
            ]),
            ..Fake::default()
        };
        let mut source = ConfigSource::new(fake);
        assert_eq!(source.tick_at(t0), Progress::Waiting(WAITING));
        assert!(source.take().is_none(), "a half file is not taken");
        assert_eq!(
            source.tick_at(t0 + Duration::from_secs(1)),
            Progress::Waiting(WAITING),
            "and a file that is still being written starts its time over"
        );
        assert_eq!(
            source.tick_at(t0 + Duration::from_secs(2)),
            Progress::Settled
        );
        let found = source.take().expect("the whole file");
        assert_eq!(found.text, whole);
        assert_eq!(found.source, Source::Esp);
    }

    /// X-DELTA-NODE-INIT-7: the operator's wrong file (it does not parse and stays the same) is
    /// taken after [`UNPARSEABLE_FOR`], as it always was: logship reads what it can of it and
    /// reports, and the node does not wait for ever. Any change of the text starts the time over;
    /// the metadata service's text is judged the same.
    #[test]
    fn x_delta_node_init_7_a_node_toml_that_stays_wrong_is_taken_as_it_is_after_the_time() {
        let t0 = Instant::now();
        let wrong = "node_id = seven\n".to_string();
        let fake = Fake {
            locals: (0..4)
                .map(|_| Looked::Found(Source::Esp, wrong.clone()))
                .collect(),
            ..Fake::default()
        };
        let mut source = ConfigSource::new(fake);
        assert_eq!(source.tick_at(t0), Progress::Waiting(WAITING));
        assert_eq!(
            source.tick_at(t0 + UNPARSEABLE_FOR - Duration::from_secs(1)),
            Progress::Waiting(WAITING)
        );
        assert_eq!(
            source.tick_at(t0 + UNPARSEABLE_FOR),
            Progress::Settled,
            "unchanged for the time: taken as it is"
        );
        assert_eq!(source.take().map(|f| f.text), Some(wrong));
        // a text that changes under the looks never gets there
        let fake = Fake {
            locals: (0..6)
                .map(|i| Looked::Found(Source::Esp, format!("node_id = {i}x\n")))
                .collect(),
            ..Fake::default()
        };
        let mut source = ConfigSource::new(fake);
        for i in 0..6u64 {
            let p = source.tick_at(t0 + Duration::from_secs(i * 20));
            assert_eq!(p, Progress::Waiting(WAITING), "look {i}");
        }
        assert!(source.take().is_none());
        // the metadata service's text: a whole one is taken at once, a wrong one waits
        let mut source = ConfigSource::new(Fake {
            metadatas: VecDeque::from([Some((Source::Metadata, "node_id = x\n".into()))]),
            ..Fake::default()
        });
        for i in 0..=u64::from(LOCAL_ONLY) {
            source.tick_at(t0 + Duration::from_secs(i));
        }
        assert!(source.take().is_none(), "a wrong metadata text waits too");
    }
}

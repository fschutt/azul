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
//! that does not parse is found too (logship reads what it can of it); fixing it is the operator's,
//! with a new file, not a retry.

use std::time::{Duration, Instant};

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
/// How long after the network path was brought up it is brought up again while nothing is found.
pub const NET_AGAIN: Duration = Duration::from_secs(30 * 60);
/// How long the boot waits for one look at the disks (the look goes on after that).
const LOCAL_LIMIT: Duration = Duration::from_secs(120);

/// The network the metadata path brought up.
#[derive(Debug, Default)]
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
            once: Once::default(),
        }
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
                self.found = Some(Found {
                    source,
                    text,
                    net: None,
                });
                return Progress::Settled;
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
        let net_due = self
            .net
            .as_ref()
            .is_none_or(|(_, at)| now.saturating_duration_since(*at) >= NET_AGAIN);
        if net_due {
            self.net = Some((self.sources.network(), now));
        }
        if let Some((source, text)) = self.sources.metadata() {
            let net = self.net.take().map(|(n, _)| n);
            self.found = Some(Found { source, text, net });
            return Progress::Settled;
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
        let (resolvers, leases) = net::configure(&[], &[]);
        NetUp { resolvers, leases }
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
                leases: Vec::new(),
            }
        }
        fn metadata(&mut self) -> Option<(Source, String)> {
            self.metadata_calls += 1;
            self.metadatas.pop_front().flatten()
        }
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
                Looked::Found(Source::Esp, "node_id = 7\n".into()),
            ]),
            ..Fake::default()
        };
        let mut source = ConfigSource::new(fake);
        assert_eq!(run(&mut source), Ok(()));
        let found = source.take().expect("node.toml was found");
        assert_eq!(found.source, Source::Esp);
        assert_eq!(found.text, "node_id = 7\n");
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
        let mut source = ConfigSource::new(Fake::default());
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

    /// node.toml from the metadata service comes with the network it needed, so init does not
    /// configure the interfaces a second time; one from a disk found after the network path began
    /// does not (its own `[[net]]` is configured).
    #[test]
    fn node_toml_from_the_metadata_service_brings_its_network_and_one_from_a_disk_does_not() {
        let t0 = Instant::now();
        let fake = Fake {
            metadatas: VecDeque::from([None, Some((Source::Metadata, "node_id = 3\n".into()))]),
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
                Looked::Found(Source::Esp, "node_id = 3\n".into()),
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
                Looked::Found(Source::FwCfg, "node_id = 1\n".into()),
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
}

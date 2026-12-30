//! Asks the signed time servers over UDP.
//!
//! What is asked and in which order is the work of `azlin_timeguard::roughtime`: every question holds the answer before it, and every
//! answer is signed. Here the packets go out and come in.
//!
//! A packet that does not fit the question does not end the wait. Somebody else can send one faster than the real server, and would
//! otherwise be able to silence it.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

use azlin_timeguard::roughtime::measure::{Question, MAX_DELAY};
use azlin_timeguard::roughtime::{Answered, Measurement, Next};
use azlin_timeguard::sources::SourceId;
use futures::future::BoxFuture;
use tokio::net::UdpSocket;
use tokio::time::{timeout, timeout_at, Instant};

use super::servers::{listed, Listed, OwnMachine, TimeServers};
use super::{Asked, Clocks, Reply, Round, Rounds};
use crate::s3d::BuildKind;
use crate::util::dns::NodeResolver;

/// So many servers are asked in a round, each of another operator as long as there are enough. Two may be silent and one may be wrong.
const SERVERS: usize = 6;

/// An answer is never longer than its question, which has 1024 bytes and a frame.
const PACKET_MAX: usize = 2048;

/// The time servers that stand in the settings of the cluster.
pub struct SignedServers<S> {
    /// Reads the setting. It is read again for every round, so a change counts without a restart.
    setting: S,
    dns: NodeResolver,
    /// The build of this server. That of a developer takes the clock of the machine when the settings name nobody.
    kind: BuildKind,
}

impl<S> SignedServers<S>
where
    S: Fn() -> Option<String> + Send + Sync + 'static,
{
    /// Servers that `setting` names, with addresses that `dns` finds.
    pub fn new(setting: S, dns: NodeResolver, kind: BuildKind) -> Arc<SignedServers<S>> {
        Arc::new(SignedServers { setting, dns, kind })
    }
}

impl<S> Rounds for SignedServers<S>
where
    S: Fn() -> Option<String> + Send + Sync + 'static,
{
    fn round<'a>(&'a self, clocks: &'a dyn Clocks) -> BoxFuture<'a, Round> {
        let setting = (self.setting)();
        match (listed(setting.as_deref()), &setting, self.kind) {
            (Listed::Servers(servers), _, _) => {
                Box::pin(async move { ask(&servers, &self.dns, clocks).await })
            }
            (Listed::Nobody(_), None, BuildKind::Dev) => OwnMachine.round(clocks),
            (Listed::Nobody(why), _, _) => Box::pin(std::future::ready(Round::Nobody(why))),
        }
    }
}

/// Asks some of `servers`, each of them twice. One that does not answer the first time is not asked again in this round.
async fn ask(servers: &TimeServers, dns: &NodeResolver, clocks: &dyn Clocks) -> Round {
    let mut asked: BTreeMap<SourceId, Reply> = BTreeMap::new();
    let mut round = match random::<8>() {
        Ok(order) => Measurement::new(servers.list(), u64::from_le_bytes(order), SERVERS),
        Err(why) => {
            log::error!(target: "azlin::time", "the time servers were not asked: {why}");
            return done(
                servers,
                &Measurement::new(servers.list(), 0, SERVERS),
                asked,
            );
        }
    };
    loop {
        let question = match random::<32>().map(|random| round.next(random)) {
            Ok(Next::Ask(question)) => question,
            Ok(Next::Done) => break,
            Err(why) => {
                log::error!(target: "azlin::time", "the round of questions ended early: {why}");
                break;
            }
        };
        let source = question.server().source;
        let reply = match asked.get(&source) {
            Some(Reply::None(_)) => {
                round.unanswered(&question);
                continue;
            }
            Some(Reply::Came) | None => {
                match one_question(&mut round, &question, servers, dns, clocks).await {
                    Ok(()) => Reply::Came,
                    Err(why) => {
                        round.unanswered(&question);
                        Reply::None(why)
                    }
                }
            }
        };
        match asked.get(&source) {
            // its first answer counts, whatever became of the second question
            Some(Reply::Came) => {}
            Some(Reply::None(_)) | None => {
                asked.insert(source, reply);
            }
        }
    }
    if let Some(two) = round.contradiction() {
        let name = |source: SourceId| {
            let place = servers.place(source);
            place.map_or_else(String::new, |place| place.host.clone())
        };
        log::error!(
            target: "azlin::time",
            "two time servers signed answers that contradict each other: {} and {}",
            name(two.earlier),
            name(two.later)
        );
    }
    done(servers, &round, asked)
}

fn done(servers: &TimeServers, round: &Measurement, asked: BTreeMap<SourceId, Reply>) -> Round {
    let asked = asked.into_iter().filter_map(|(source, reply)| {
        let place = servers.place(source)?;
        Some(Asked {
            source,
            address: format!("{}:{}", place.host, place.port),
            operator: place.operator.clone(),
            reply,
        })
    });
    Round::Asked {
        servers: asked.collect(),
        answers: round.readings(),
    }
}

/// Sends one question and waits for its answer, for at most [`MAX_DELAY`]. The error is a text for the status.
async fn one_question(
    round: &mut Measurement,
    question: &Question,
    servers: &TimeServers,
    dns: &NodeResolver,
    clocks: &dyn Clocks,
) -> Result<(), String> {
    let place = servers
        .place(question.server().source)
        .ok_or("the list has no address for it")?;
    let wait = MAX_DELAY.to_duration();
    let addresses = timeout(wait, dns.lookup(&place.host))
        .await
        .map_err(|_| "its name was not found in time".to_owned())?
        .map_err(|why| format!("its name was not found: {why}"))?;
    let to = addresses.first().ok_or("its name has no address")?;
    let from: IpAddr = match to {
        IpAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
        IpAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
    };
    let not_sent = |why: std::io::Error| format!("the question was not sent: {why}");
    let socket = UdpSocket::bind(SocketAddr::new(from, 0))
        .await
        .map_err(not_sent)?;
    // a connected socket hears this address only
    socket
        .connect(SocketAddr::new(*to, place.port))
        .await
        .map_err(not_sent)?;
    let until = Instant::now() + wait;
    let sent = clocks.moment().steady;
    socket.send(question.packet()).await.map_err(not_sent)?;
    let mut packet = vec![0u8; PACKET_MAX];
    let mut instead = "no answer came".to_owned();
    loop {
        let len = match timeout_at(until, socket.recv(&mut packet)).await {
            Ok(Ok(len)) => len,
            Ok(Err(why)) => return Err(format!("no answer came: {why}")),
            Err(_) => return Err(instead),
        };
        let received = clocks.moment().steady;
        let packet = packet.get(..len).unwrap_or_default();
        match round.answered(question, packet, sent, received) {
            Answered::Taken => return Ok(()),
            Answered::Refused(why) => instead = format!("the answer was thrown away: {why}"),
            Answered::TooSlow => return Err("the answer was too slow".to_owned()),
            Answered::OutOfTurn => return Err("the question was over".to_owned()),
        }
    }
}

/// Bytes that nobody can guess.
fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes)
        .map_err(|why| format!("this machine gave no random numbers: {why}"))?;
    Ok(bytes)
}

#[cfg(test)]
#[path = "ask_test.rs"]
mod tests;

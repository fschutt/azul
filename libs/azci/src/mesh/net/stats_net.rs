//! The machines of a network hand each other the sums of their jobs ([`crate::stats`]), so that `azci stats` on any of them shows all. The
//! questions and the answers are those of `azlin_metrics::tally::exchange`; here is the way they go: one stream for each question
//! ([`Ask::Stats`]), answered by its first line ([`Said::Stats`]) and the bytes behind it.
//!
//! A machine that serves asks each other member every few minutes. What the others counted is taken from themselves, and that of a machine that
//! is no member any more from whoever has it.

use std::{path::PathBuf, sync::Arc, time::{Duration, Instant}};

use azlin_metrics::tally::{
    cell::{hour_of, ServerId},
    exchange::{self, Members, Other, Shelves, MOST_ANSWER},
    shelf::Shelf,
};
use iroh::Endpoint;
use tokio::runtime::Handle;

use super::{
    client::Target,
    link::{Link, Talk},
    serve::Server,
    talk::{Ask, Said},
    util::s,
};
use crate::{clock::now_s, stats};

/// The time before the first round, and between two rounds.
const FIRST: Duration = Duration::from_secs(20);
const EVERY: Duration = Duration::from_secs(300);
/// The time a machine has for an answer, and for all of a round: one that is slow must not keep the others waiting.
const ANSWER_TIME: Duration = Duration::from_secs(30);
const ROUND_TIME: Duration = Duration::from_secs(120);
/// How long a question waits for the answers before it: they are made one at a time, because each reads the folder that the jobs write.
const QUEUE_TIME: Duration = Duration::from_secs(10);
/// The one folder of the jobs, as the machines name it.
static NAME: &str = "jobs";

/// The folder of the sums of this machine, for its network.
struct Folder {
    dir: PathBuf,
    network: String,
}

impl Shelves for Folder {
    fn names(&self) -> Vec<String> {
        vec![NAME.to_string()]
    }

    fn with(&self, name: &str, work: &mut dyn FnMut(&mut Shelf)) -> bool {
        name == NAME && stats::with_shelf(&self.dir, &self.network, work).is_ok()
    }

    fn fits(&self, subject: &str) -> bool {
        !subject.is_empty()
    }
}

/// The folder and the members, from one look at the list: the sums of a network are for its members only.
fn here(server: &Server) -> Result<(Folder, Members), String> {
    let view = server.list()?;
    let dir = server.store.as_ref().map(stats::folder).ok_or("this machine keeps no sums")?;
    let own = server.identity.id();
    let others = view.others(&own).filter_map(|member| ServerId::parse(&member.id_text())).collect();
    Ok((Folder { dir, network: view.id() }, Members { own: ServerId::parse(&own.to_string()).ok_or("this machine has no id")?, others }))
}

/// Answers a question of the member `from`.
pub async fn answer(server: &Server, from: &str, talk: &mut Talk, question: &str) -> Result<(), String> {
    let _turn = tokio::time::timeout(QUEUE_TIME, server.sums.acquire()).await.map_err(|_| "busy")?.map_err(s)?;
    let ((folder, members), from) = (here(server)?, ServerId::parse(from).ok_or("the machine has no id")?);
    let question = question.to_string();
    let answer = move || exchange::reply(&folder, &members, from, &question.split(' ').collect::<Vec<_>>());
    let (first, body) = tokio::task::spawn_blocking(answer).await.map_err(s)?;
    talk.reply(&Said::Stats { first }, &body).await.map_err(s)
}

/// Another machine, asked over one link.
struct Linked {
    id: ServerId,
    link: Link,
    handle: Handle,
    until: Instant,
}


impl Other for Linked {
    fn id(&self) -> ServerId {
        self.id
    }

    fn ask(&self, question: &str) -> Result<(String, Vec<u8>), String> {
        let left = self.until.saturating_duration_since(Instant::now()).min(ANSWER_TIME);
        match self.handle.block_on(self.link.ask(&Ask::Stats { ask: question.to_string() }, &[], MOST_ANSWER, left))? {
            (Said::Stats { first }, body) => Ok((first, body)),
            (other, _) => Err(other.instead_of("its sums")),
        }
    }
}

/// Asks every other machine once. The answers: the name of the machine, and how many sums are new.
pub async fn round(server: &Server, endpoint: &Endpoint) -> Vec<(String, Result<usize, String>)> {
    let (Some(_), Ok(view)) = (&server.store, server.list()) else { return Vec::new() };
    let caller = server.caller_on(endpoint);
    let mut out = Vec::new();
    for member in view.others(&server.identity.id()) {
        let result = async {
            let id = ServerId::parse(&member.id_text()).ok_or("it has no id")?;
            let link = caller.call(&Target::of(&server.home, member)).await?;
            // A machine that was off when the list of members changed gets the new one here, or gives it: with two lists nothing is exchanged.
            if let Ok(pong) = caller.ping(&link).await {
                // drop: only a line to print; whether the lists are the same shows in the exchange
                let _ = caller.sync(&link, &pong).await;
            }
            let (folder, members) = here(server)?;
            let other = Linked { id, link: link.clone(), handle: Handle::current(), until: Instant::now() + ROUND_TIME };
            let taken = tokio::task::spawn_blocking(move || exchange::round(&folder, &members, &other, hour_of(now_s()))).await.map_err(s)?;
            link.close();
            taken
        }
        .await;
        out.push((member.name.clone(), result));
    }
    out
}

/// Gives this machine the id and the name of the list in the sums.
fn name_own(server: &Server) -> Result<(), String> {
    let view = server.list()?;
    let own = server.identity.id();
    let name = view.find(&own).map_or_else(|| server.name.clone(), |member| member.name.clone());
    let dir = server.store.as_ref().map(stats::folder).ok_or("this machine keeps no sums")?;
    stats::name_machine(&dir, &stats::Machine { id: ServerId::parse(&own.to_string()).ok_or("this machine has no id")?, name, network: view.id() })
}

/// Asks the others until the task is dropped. A machine that is off is no news: a laptop is off most of the time.
pub async fn watch(server: Arc<Server>, endpoint: Endpoint) {
    if server.store.is_none() {
        return;
    }
    let mut said = String::new();
    let mut wait = FIRST;
    loop {
        let own = Arc::clone(&server);
        // Each time: the machine may have another name or another network since.
        match tokio::task::spawn_blocking(move || name_own(&own)).await.map_err(s).and_then(|named| named) {
            Ok(()) => said.clear(),
            Err(why) if why != said => {
                server.say(&format!("the sums of the jobs stay on this machine: {why}"));
                said = why;
            }
            Err(_) => {}
        }
        tokio::time::sleep(wait).await;
        if said.is_empty() {
            let _ = round(&server, &endpoint).await;
        }
        wait = EVERY;
    }
}

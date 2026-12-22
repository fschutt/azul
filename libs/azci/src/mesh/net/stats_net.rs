//! The machines of a network hand each other the sums of their jobs ([`crate::stats`]), so that `azci stats` on any of them shows all. The
//! questions and the answers are those of `azlin_metrics::tally::exchange`; here is the way they go: one stream for each question,
//! `{"t": "stats", "ask": QUESTION}`, answered by `{"t": "stats", "first": LINE, "bytes": N}` and N bytes in pieces.
//!
//! A machine that serves asks each other member every few minutes. What the others counted is taken from themselves, and that of a machine that
//! is no member any more from whoever has it.

use std::{path::PathBuf, sync::Arc, time::{Duration, Instant}};

use azlin_metrics::tally::{
    cell::{hour_of, ServerId},
    exchange::{self, Members, Other, Shelves, MOST_ANSWER},
    shelf::Shelf,
};
use iroh::{endpoint::{Connection, SendStream}, Endpoint, EndpointId};
use serde_json::{json, Value};
use tokio::runtime::Handle;

use super::{
    client::{hints_of, ping, sync_list},
    endpoint,
    serve::Server,
    util::s,
    wire::{recv_frame, recv_json, send_json, send_log, text, Frame},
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
    let list = server.list()?.list;
    let dir = server.store.as_ref().map(stats::folder).ok_or("this machine keeps no sums")?;
    let own = server.identity.id_hex();
    let others = list.devices.iter().filter(|device| device.id != own).filter_map(|device| ServerId::parse(&device.id)).collect();
    Ok((Folder { dir, network: list.id() }, Members { own: ServerId::parse(&own).ok_or("this machine has no id")?, others }))
}

/// Answers a question of the member `from`.
pub async fn answer(server: &Server, from: &str, send: &mut SendStream, request: &Value) -> Result<(), String> {
    let _turn = tokio::time::timeout(QUEUE_TIME, server.sums.acquire()).await.map_err(|_| "busy")?.map_err(s)?;
    let ((folder, members), from) = (here(server)?, ServerId::parse(from).ok_or("the machine has no id")?);
    let question = text(request, "ask")?.to_string();
    let answer = move || exchange::reply(&folder, &members, from, &question.split(' ').collect::<Vec<_>>());
    let (first, body) = tokio::task::spawn_blocking(answer).await.map_err(s)?;
    send_json(send, &json!({"t": "stats", "first": first, "bytes": body.len()})).await?;
    send_log(send, &body).await
}

/// Another machine, asked over one connection.
struct Linked {
    id: ServerId,
    conn: Connection,
    handle: Handle,
    until: Instant,
}

async fn ask(conn: &Connection, question: &str) -> Result<(String, Vec<u8>), String> {
    let (mut send, mut recv) = conn.open_bi().await.map_err(s)?;
    send_json(&mut send, &json!({"t": "stats", "ask": question})).await?;
    let _ = send.finish();
    let head = recv_json(&mut recv).await?;
    if text(&head, "t") != Ok("stats") {
        // An azci from before this question answers with an error.
        return Ok(("unknown".to_string(), Vec::new()));
    }
    let bytes = head.get("bytes").and_then(Value::as_u64).and_then(|bytes| usize::try_from(bytes).ok()).filter(|bytes| *bytes <= MOST_ANSWER).ok_or("its answer is too long")?;
    let mut body = Vec::new();
    while body.len() < bytes {
        match recv_frame(&mut recv).await? {
            Frame::Log(piece) if !piece.is_empty() && body.len() + piece.len() <= bytes => body.extend_from_slice(&piece),
            _ => return Err("its answer is broken".to_string()),
        }
    }
    Ok((text(&head, "first")?.to_string(), body))
}

impl Other for Linked {
    fn id(&self) -> ServerId {
        self.id
    }

    fn ask(&self, question: &str) -> Result<(String, Vec<u8>), String> {
        let left = self.until.saturating_duration_since(Instant::now()).min(ANSWER_TIME);
        self.handle.block_on(async { tokio::time::timeout(left, ask(&self.conn, question)).await.map_err(|_| "it did not answer in time".to_string())? })
    }
}

/// Asks every other machine once. The answers: the name of the machine, and how many sums are new.
pub async fn round(server: &Server, endpoint: &Endpoint) -> Vec<(String, Result<usize, String>)> {
    let (Some(_), Ok(signed)) = (&server.store, server.list()) else { return Vec::new() };
    let mut out = Vec::new();
    for device in signed.list.devices.iter().filter(|device| device.id != server.identity.id_hex()) {
        let result = async {
            let id = ServerId::parse(&device.id).ok_or("it has no id")?;
            let conn = endpoint::connect(endpoint, device.id.parse::<EndpointId>().map_err(s)?, &hints_of(&server.home, &device.id)).await?;
            // A machine that was off when the list of members changed gets the new one here, or gives it: with two lists nothing is exchanged.
            if let Ok(pong) = ping(&conn).await {
                sync_list(&conn, &server.home, &pong).await;
            }
            let (folder, members) = here(server)?;
            let other = Linked { id, conn: conn.clone(), handle: Handle::current(), until: Instant::now() + ROUND_TIME };
            let taken = tokio::task::spawn_blocking(move || exchange::round(&folder, &members, &other, hour_of(now_s()))).await.map_err(s)?;
            conn.close(0u32.into(), b"done");
            taken
        }
        .await;
        out.push((device.name.clone(), result));
    }
    out
}

/// Gives this machine the id and the name of the list in the sums.
fn name_own(server: &Server) -> Result<(), String> {
    let list = server.list()?.list;
    let own = server.identity.id_hex();
    let name = list.find(&own).map(|device| device.name.clone()).unwrap_or_else(|| server.name.clone());
    let dir = server.store.as_ref().map(stats::folder).ok_or("this machine keeps no sums")?;
    stats::name_machine(&dir, &stats::Machine { id: ServerId::parse(&own).ok_or("this machine has no id")?, name, network: list.id() })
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

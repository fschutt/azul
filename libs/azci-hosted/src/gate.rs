//! What a server of Azlin does with a job that comes with a ticket: once, for this job and this client, and every hold ended.
//!
//! The journal is one small file for each hold, in a folder of the server. It says what is about to happen BEFORE it happens:
//!
//! ```text
//! taken     the ticket and the placement are good; nobody has it twice on this server
//! asked     the token server is asked for the start
//! running   the start was given; the seconds used so far
//! ended     the job is over; the receipt that is sent, again and again until it is taken
//! settled | released | refused | lost        nothing is left to do
//! ```
//!
//! A server that died reads the folder at its next start ([`Gate::recover`]): `taken` and `asked` ran nothing and are
//! released, `running` and `ended` are settled with what was written last. So no hold is both, and none is forgotten; if the
//! server never comes back, the token server releases the hold by itself an hour after its end.

use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
};

use azlin_contract::credits::{SettleAnswer, SettleRequest, StartAnswer};
use azlin_credits::server::ticket::Ticket;
use serde::{Deserialize, Serialize};

use crate::{
    keys::Public,
    meter::Meter,
    nodes::{Node, NodeList},
    placement::Placement,
};

/// How often the token server is asked again for the same thing before the server gives up for now.
const TRIES: usize = 3;
/// How long after its end a receipt counts (the token server's `RECEIPT_S`).
const RECEIPT_S: u64 = azlin_credits::server::config::RECEIPT_S;
/// The most holds whose files a server keeps.
const MAX_FILES: usize = 10_000;

/// Why the token server did not do what was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// It said no, and asking again changes nothing: its code and its line.
    Refused { code: String, message: String },
    /// No answer, or one of the kind that passes.
    Later(String),
}

/// The token server's three routes for a server that runs jobs, each signed with the server's key by whoever implements it.
pub trait Ledger {
    /// # Errors
    /// [`Why`].
    fn start(&self, hold: &str) -> Result<StartAnswer, Why>;
    /// # Errors
    /// [`Why`].
    fn settle(&self, receipt: &SettleRequest) -> Result<SettleAnswer, Why>;
    /// # Errors
    /// [`Why`].
    fn release(&self, hold: &str) -> Result<(), Why>;
}

/// What the client shows with its job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub ticket: String,
    /// Hex, as the token server gave it.
    pub signature: String,
    pub placement: String,
    /// Hex, as the entry gave it.
    pub placement_signature: String,
}

/// A job that was let in and has not started.
#[derive(Debug, Clone)]
pub struct Admitted {
    pub ticket: Ticket,
    pub placement: Placement,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Stage {
    Taken,
    Asked,
    Running,
    Ended,
    Settled,
    Released,
    Refused,
    /// Its receipt came too late: Azlin bears the run.
    Lost,
}

impl Stage {
    fn is_over(self) -> bool {
        matches!(self, Stage::Settled | Stage::Released | Stage::Refused | Stage::Lost)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    hold: String,
    spec: String,
    device: String,
    stage: Stage,
    expires_at: u64,
    cpu_s: u64,
    egress_bytes: u64,
}

/// The gate of one server.
pub struct Gate {
    dir: PathBuf,
    me: Node,
    entry: Public,
    ticket: Public,
}

/// Whether `hold` can be the name of a file: what the token server makes, and nothing that leads elsewhere.
fn is_hold_id(hold: &str) -> bool {
    (1..=80).contains(&hold.len()) && hold.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

impl Gate {
    /// The gate of the server `id`, which `list` names, with its journal in `dir`.
    ///
    /// # Errors
    /// The server is not on the list; the folder cannot be made.
    pub fn open(dir: &Path, list: &NodeList, id: &str) -> Result<Gate, String> {
        let me = list.node(id).cloned().ok_or("this machine is not on the list of Azlin's servers")?;
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Gate { dir: dir.to_path_buf(), me, entry: list.entry.clone(), ticket: list.ticket.clone() })
    }

    /// Lets a job in, or says why not. `device`: the machine at the other end of the connection; `spec`: the digest of the
    /// job it sends. What is let in is written down, so the same ticket opens this server once.
    ///
    /// # Errors
    /// One line for the client. Nothing was written and nothing has to be released.
    pub fn admit(&self, offer: &Offer, device: &str, spec: &str, now_s: u64) -> Result<Admitted, String> {
        let ticket = Ticket::open(&offer.ticket, &offer.signature, self.ticket.suite, &self.ticket.keys, now_s)
            .ok_or("the ticket is not one of Azlin's, or its time is over")?;
        let placement = Placement::open(&offer.placement, &offer.placement_signature, &self.entry, now_s)
            .ok_or("the placement is not one of Azlin's, or its time is over")?;
        if placement.hold != ticket.hold || !is_hold_id(&ticket.hold) {
            return Err("the ticket and the placement are of two jobs".into());
        }
        if placement.node != self.me.id {
            return Err("this job was placed on another server".into());
        }
        if ticket.class != self.me.class {
            return Err(format!("this server is a {}, and the ticket is for a {}", self.me.class, ticket.class));
        }
        if placement.device != device {
            return Err("this job was placed for another machine".into());
        }
        if placement.spec != spec {
            return Err("this is another job than the one that was placed".into());
        }
        self.tidy(now_s);
        let record = Record {
            hold: ticket.hold.clone(),
            spec: spec.into(),
            device: device.into(),
            stage: Stage::Taken,
            expires_at: ticket.expires_at,
            cpu_s: 0,
            egress_bytes: 0,
        };
        let text = serde_json::to_vec(&record).map_err(|e| e.to_string())?;
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(self.path(&ticket.hold)).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                "this ticket was used on this server already".to_string()
            } else {
                format!("the server cannot note the job: {e}")
            }
        })?;
        file.write_all(&text).and_then(|()| file.sync_all()).map_err(|e| format!("the server cannot note the job: {e}"))?;
        Ok(Admitted { ticket, placement })
    }

    /// Asks the token server for the start. The job runs only with the meter this gives.
    ///
    /// # Errors
    /// One line for the client; the job does not run. The hold is released, now or by [`Gate::recover`].
    pub fn start(&self, ledger: &dyn Ledger, job: &Admitted) -> Result<Meter, String> {
        let hold = &job.ticket.hold;
        self.change(hold, |r| r.stage = Stage::Asked)?;
        let mut last = String::new();
        for _ in 0..TRIES {
            match ledger.start(hold) {
                Ok(started) => {
                    self.change(hold, |r| r.stage = Stage::Running)?;
                    return Ok(Meter { ticket: job.ticket.clone(), stop_at: started.stop_at, cores: self.me.cores });
                }
                Err(Why::Refused { message, .. }) => {
                    // Another server has it, or it is over: nothing of ours is held.
                    self.change(hold, |r| r.stage = Stage::Refused)?;
                    return Err(message);
                }
                Err(Why::Later(why)) => last = why,
            }
        }
        let _still_open = self.release(ledger, hold);
        Err(format!("the token server does not answer, so the job was not started: {last}"))
    }

    /// Notes what a running job has used, for the case that this server dies.
    ///
    /// # Errors
    /// The note was not written.
    pub fn measured(&self, hold: &str, cpu_s: u64, egress_bytes: u64) -> Result<(), String> {
        self.change(hold, |r| {
            if r.stage == Stage::Running {
                r.cpu_s = r.cpu_s.max(cpu_s);
                r.egress_bytes = r.egress_bytes.max(egress_bytes);
            }
        })
    }

    /// The job is over: the receipt is written down and sent. `None`: the token server did not take it yet, and
    /// [`Gate::recover`] sends it again.
    ///
    /// # Errors
    /// The receipt could not be written, or was refused for good.
    pub fn end(&self, ledger: &dyn Ledger, meter: &Meter, cpu_ms: u64, egress_bytes: u64) -> Result<Option<SettleAnswer>, String> {
        let (cpu_s, egress_bytes) = meter.receipt(cpu_ms, egress_bytes);
        let hold = &meter.ticket.hold;
        self.change(hold, |r| {
            r.stage = Stage::Ended;
            r.cpu_s = cpu_s;
            r.egress_bytes = egress_bytes;
        })?;
        self.settle(ledger, hold)
    }

    /// The job did not run after all (its files did not arrive): the hold is given back.
    pub fn never_ran(&self, ledger: &dyn Ledger, job: &Admitted) {
        let _still_open = self.release(ledger, &job.ticket.hold);
    }

    fn settle(&self, ledger: &dyn Ledger, hold: &str) -> Result<Option<SettleAnswer>, String> {
        let record = self.read(hold)?;
        let receipt = SettleRequest { hold: hold.into(), cpu_s: record.cpu_s, egress_bytes: record.egress_bytes };
        for _ in 0..TRIES {
            match ledger.settle(&receipt) {
                Ok(answer) => {
                    self.change(hold, |r| r.stage = Stage::Settled)?;
                    return Ok(Some(answer));
                }
                Err(Why::Refused { message, .. }) => {
                    self.change(hold, |r| r.stage = Stage::Lost)?;
                    return Err(message);
                }
                Err(Why::Later(_)) => {}
            }
        }
        Ok(None)
    }

    /// Whether the hold is given back.
    fn release(&self, ledger: &dyn Ledger, hold: &str) -> bool {
        for _ in 0..TRIES {
            match ledger.release(hold) {
                // Refused: it was released before, or has run out. Nothing is held either way.
                Ok(()) | Err(Why::Refused { .. }) => return self.change(hold, |r| r.stage = Stage::Released).is_ok(),
                Err(Why::Later(_)) => {}
            }
        }
        false
    }

    /// Ends what is still open: at the start of the server, when no job runs, and every few minutes for the holds in
    /// `running` (the jobs that run now), which it leaves alone. What it could not do comes back in words.
    pub fn recover(&self, ledger: &dyn Ledger, running: &[String], now_s: u64) -> Vec<String> {
        let mut out = Vec::new();
        for record in self.records() {
            if record.stage.is_over() || running.contains(&record.hold) {
                continue;
            }
            if now_s > record.expires_at.saturating_add(RECEIPT_S) {
                if let Err(why) = self.change(&record.hold, |r| r.stage = Stage::Lost) {
                    out.push(why);
                }
                out.push(format!("{}: ended without a receipt", record.hold));
                continue;
            }
            match record.stage {
                Stage::Taken | Stage::Asked => {
                    if !self.release(ledger, &record.hold) {
                        out.push(format!("{}: not released yet", record.hold));
                    }
                }
                _ => match self.settle(ledger, &record.hold) {
                    Ok(Some(_)) => {}
                    Ok(None) => out.push(format!("{}: the receipt was not taken yet", record.hold)),
                    Err(why) => out.push(format!("{}: {why}", record.hold)),
                },
            }
        }
        out
    }

    fn path(&self, hold: &str) -> PathBuf {
        self.dir.join(format!("{hold}.json"))
    }

    fn read(&self, hold: &str) -> Result<Record, String> {
        let path = self.path(hold);
        let text = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        serde_json::from_slice(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Changes a record: a new file in the place of the old one, on the disk before anything that follows from it.
    fn change(&self, hold: &str, change: impl FnOnce(&mut Record)) -> Result<(), String> {
        let mut record = self.read(hold)?;
        change(&mut record);
        let (path, next) = (self.path(hold), self.dir.join(format!("{hold}.next")));
        let text = serde_json::to_vec(&record).map_err(|e| e.to_string())?;
        let written = fs::File::create(&next).and_then(|mut file| {
            file.write_all(&text)?;
            file.sync_all()?;
            fs::rename(&next, &path)
        });
        written.map_err(|e| format!("{}: {e}", path.display()))
    }

    fn records(&self) -> Vec<Record> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut found: Vec<Record> = entries
            .flatten()
            .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".json")).map(str::to_string))
            .filter_map(|hold| self.read(&hold).ok())
            .collect();
        found.sort_by(|a, b| a.expires_at.cmp(&b.expires_at).then_with(|| a.hold.cmp(&b.hold)));
        found
    }

    /// Removes the files of holds that are over and whose tickets can no longer be shown to this server.
    fn tidy(&self, now_s: u64) {
        let records = self.records();
        let full = records.len() >= MAX_FILES;
        for record in records {
            if record.stage.is_over() && (full || now_s > record.expires_at.saturating_add(RECEIPT_S)) && now_s > record.expires_at {
                let _gone = fs::remove_file(self.path(&record.hold));
            }
        }
    }
}

#[cfg(test)]
#[path = "gate_test.rs"]
mod tests;

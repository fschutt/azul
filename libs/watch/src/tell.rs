//! What the watch has to say goes to every other server at once, each over a thread of its own: one that is slow or gone holds up no other one.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};

use crate::{
    alert::Alert,
    desk::{Question, Reply},
    now_ms,
    room::{By, Room},
    signed::Signed,
};

/// The most alerts that wait for one server. Those that any program can cause take at most half of the places, and the others the other half: a flood
/// from an app leaves the way free for a sign-in.
pub const MOST_WAITING: usize = 256;
/// How long a server has for its answer.
const ANSWER_TIME: Duration = Duration::from_secs(5);
/// The wait after a try that failed.
const AGAIN: Duration = Duration::from_secs(1);

/// The way to the other servers: the program has it.
pub trait Line: Send + Sync + 'static {
    /// Asks the server with this id, over a link that proves who it is. A link that is there is used again.
    ///
    /// # Errors
    ///
    /// Why there is no answer.
    fn ask(&self, server: &str, question: &[u8], wait: Duration) -> Result<Vec<u8>, String>;
}

struct Letter {
    name: String,
    by: By,
    at_ms: u64,
    words: Vec<u8>,
}

#[derive(Default)]
struct Waiting {
    alerts: VecDeque<Arc<Letter>>,
    beat: Option<Arc<Vec<u8>>>,
    left_out: u64,
    is_over: bool,
}

impl Waiting {
    fn has_place(&self, by: By) -> bool {
        self.alerts.iter().filter(|letter| letter.by == by).count() < MOST_WAITING / 2
    }

    /// The alert that goes next. What any program can cause waits for the others: an app that fills its places on purpose holds up no sign-in, and whoever
    /// signed in has no time to stop the watch before it is told.
    fn first(&self) -> Option<&Arc<Letter>> {
        self.alerts.iter().find(|letter| letter.by == By::Rights).or_else(|| self.alerts.front())
    }

    /// The server has the alert, or will never take it. Another one may stand in front meanwhile.
    fn is_through(&mut self, letter: &Arc<Letter>) {
        self.alerts.retain(|waiting| !Arc::ptr_eq(waiting, letter));
    }
}

#[derive(Default)]
struct Mail {
    waiting: Mutex<Waiting>,
    comes: Condvar,
}

impl Mail {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut Waiting)) {
        change(&mut self.lock());
        self.comes.notify_all();
    }
}

/// A line for the log of the program.
pub type Say = Arc<dyn Fn(&str) + Send + Sync>;

/// The senders.
pub struct Tell {
    line: Arc<dyn Line>,
    say: Say,
    mails: BTreeMap<String, Arc<Mail>>,
}

impl Tell {
    #[must_use]
    pub fn new(line: Arc<dyn Line>, say: Say) -> Tell {
        Tell { line, say, mails: BTreeMap::new() }
    }

    /// The servers that are told, from now on. The new ones: they have not heard what was said before.
    pub fn servers<'a>(&mut self, servers: impl Iterator<Item = &'a String>) -> Vec<String> {
        let wanted: Vec<&String> = servers.collect();
        self.mails.retain(|server, mail| {
            let stays = wanted.contains(&server);
            if !stays {
                mail.change(|waiting| waiting.is_over = true);
            }
            stays
        });
        let mut new = Vec::new();
        for server in wanted {
            if self.mails.contains_key(server) {
                continue;
            }
            let mail = Arc::new(Mail::default());
            let (line, say, own, id) = (Arc::clone(&self.line), Arc::clone(&self.say), Arc::clone(&mail), server.clone());
            match thread::Builder::new().name("watch-tell".to_string()).spawn(move || send(&*line, &*say, &own, &id)) {
                Ok(_) => {
                    self.mails.insert(server.clone(), mail);
                    new.push(server.clone());
                }
                // it is tried again with the next look
                Err(error) => (self.say)(&format!("no thread to tell another server: {error}")),
            }
        }
        new
    }

    /// Tells the alert to `only`, or to all.
    pub fn alert(&self, name: &str, at_ms: u64, signed: &Signed, only: Option<&str>) {
        let words = serde_json::to_vec(&Question::Alert { signed: signed.clone() }).unwrap_or_default();
        // one that cannot be read goes with the ones that any program can cause
        let by = signed.read::<Alert>().map_or(By::AnyProgram, |alert| Room::of(&alert.what).by());
        let letter = Arc::new(Letter { name: name.to_string(), by, at_ms, words });
        for mail in self.mails.iter().filter(|(server, _)| only.is_none_or(|only| only == server.as_str())).map(|(_, mail)| mail) {
            mail.change(|waiting| {
                if waiting.has_place(by) {
                    waiting.alerts.push_back(Arc::clone(&letter));
                } else {
                    waiting.left_out += 1;
                }
            });
        }
    }

    /// Gives the sign of life; one that still waits is replaced.
    pub fn beat(&self, signed: &Signed) {
        let words = Arc::new(serde_json::to_vec(&Question::Beat { signed: signed.clone() }).unwrap_or_default());
        self.mails.values().for_each(|mail| mail.change(|waiting| waiting.beat = Some(Arc::clone(&words))));
    }

    /// The most alerts that one server did not get because too many waited, since the last question. A server that still takes none is not counted
    /// yet: the word about it would be left out too.
    #[must_use]
    pub fn left_out(&self) -> u64 {
        self.mails
            .values()
            .map(|mail| {
                let mut waiting = mail.lock();
                if waiting.has_place(By::AnyProgram) && waiting.has_place(By::Rights) { std::mem::take(&mut waiting.left_out) } else { 0 }
            })
            .max()
            .unwrap_or(0)
    }

    /// Whether every server has every alert.
    #[must_use]
    pub fn is_done(&self) -> bool {
        self.mails.values().all(|mail| mail.lock().alerts.is_empty())
    }
}

impl Drop for Tell {
    fn drop(&mut self) {
        self.mails.values().for_each(|mail| mail.change(|waiting| waiting.is_over = true));
    }
}

enum Next {
    Alert(Arc<Letter>),
    Beat(Arc<Vec<u8>>),
}

fn next(mail: &Mail) -> Option<Next> {
    let mut waiting = mail.lock();
    loop {
        if waiting.is_over {
            return None;
        }
        // An alert stays until the server has it. The sign of life comes behind all of them: it says how many there were, so none is called missing that only
        // waits.
        if let Some(letter) = waiting.first() {
            return Some(Next::Alert(Arc::clone(letter)));
        }
        if let Some(beat) = waiting.beat.take() {
            return Some(Next::Beat(beat));
        }
        waiting = mail.comes.wait(waiting).unwrap_or_else(PoisonError::into_inner);
    }
}

fn send(line: &dyn Line, say: &(dyn Fn(&str) + Send + Sync), mail: &Mail, server: &str) {
    let mut trouble = String::new();
    let short = crate::cut(server, 12);
    while let Some(next) = next(mail) {
        let words = match &next {
            Next::Alert(letter) => &letter.words,
            Next::Beat(words) => words.as_ref(),
        };
        let said = line.ask(server, words, ANSWER_TIME).and_then(|reply| serde_json::from_slice::<Reply>(&reply).map_err(|error| error.to_string()));
        let failed = match (said, &next) {
            (Ok(Reply::Taken), Next::Alert(letter)) => {
                mail.lock().is_through(letter);
                say(&format!("alert {} is at {short} after {} ms", letter.name, now_ms().saturating_sub(letter.at_ms)));
                None
            }
            (Ok(Reply::Taken), Next::Beat(_)) => None,
            // it will not take it the next time either
            (Ok(Reply::Refused { why }), Next::Alert(letter)) => {
                mail.lock().is_through(letter);
                say(&format!("alert {} is not taken by {short}: {why}", letter.name));
                None
            }
            (Ok(Reply::Refused { why }), Next::Beat(_)) => Some(format!("the sign of life is not taken: {why}")),
            (Ok(Reply::State { .. } | Reply::NoWatch | Reply::NotKnown), _) => Some("the server gave another answer: its program is older or newer".to_string()),
            (Err(why), _) => Some(why),
        };
        match failed {
            None => trouble.clear(),
            Some(why) => {
                if why != trouble {
                    say(&format!("{short} is not told: {why}"));
                    trouble = why;
                }
                thread::sleep(AGAIN);
            }
        }
    }
}

#[cfg(test)]
#[path = "tell_test.rs"]
mod tests;

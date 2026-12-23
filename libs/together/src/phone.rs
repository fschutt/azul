//! A guest's questions to the device the document lies on: the thread that reads the folder asks and waits, the
//! program sends the questions over the connection and hands the answers in.

use std::{
    collections::BTreeMap,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use azlin_space_kit::{Answer, Question};
use azul_storage::DriveError;

/// After so long without an answer a question is sent again, and then after twice as long. (The connection loses
/// nothing: only one that began anew needs that, and a device that has much to do is not asked more for it.)
const AGAIN: Duration = Duration::from_millis(1_500);
/// How often.
const TIMES: u32 = 4;
/// How long the asker waits when it was too much at once.
const LATER: Duration = Duration::from_millis(300);

#[derive(Default)]
struct Lines {
    next: u32,
    out: Vec<(u32, Vec<u8>)>,
    waiting: BTreeMap<u32, Option<Answer>>,
    /// Somebody is at the other end.
    up: bool,
    closed: bool,
}

/// The two ends of it.
#[derive(Clone, Default)]
pub(crate) struct Phone(Arc<(Mutex<Lines>, Condvar)>);

impl Phone {
    fn lock(&self) -> MutexGuard<'_, Lines> {
        self.0 .0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks and waits for the answer.
    pub(crate) fn ask(&self, question: &Question, from: u64) -> Result<Answer, DriveError> {
        let bytes = question.encode(from);
        for _ in 0..20 {
            match self.once(&bytes)? {
                Answer::Later => std::thread::sleep(LATER),
                answer => return Ok(answer),
            }
        }
        Err(DriveError::Transport(String::from("the device that has the document is busy")))
    }

    fn once(&self, bytes: &[u8]) -> Result<Answer, DriveError> {
        let gone = || DriveError::Transport(String::from("the device that has the document is not there"));
        let id = {
            let mut lines = self.lock();
            lines.next = lines.next.wrapping_add(1);
            let id = lines.next;
            lines.waiting.insert(id, None);
            id
        };
        let mut lines = self.lock();
        for time in 0..TIMES {
            if lines.up {
                lines.out.push((id, bytes.to_vec()));
            } else {
                // One wait for somebody to come, and no more: there is other work.
                lines = self.0 .1.wait_timeout_while(lines, AGAIN, |l| !l.up && !l.closed).unwrap_or_else(PoisonError::into_inner).0;
                if !lines.up {
                    break;
                }
                lines.out.push((id, bytes.to_vec()));
            }
            let until = Instant::now() + AGAIN * 2u32.pow(time);
            while let Some(left) = until.checked_duration_since(Instant::now()) {
                if let Some(Some(answer)) = lines.waiting.get(&id) {
                    let answer = answer.clone();
                    lines.waiting.remove(&id);
                    return Ok(answer);
                }
                if lines.closed {
                    lines.waiting.remove(&id);
                    return Err(gone());
                }
                lines = self.0 .1.wait_timeout(lines, left).unwrap_or_else(PoisonError::into_inner).0;
            }
        }
        lines.waiting.remove(&id);
        Err(gone())
    }

    /// The questions to send now.
    pub(crate) fn take_out(&self) -> Vec<(u32, Vec<u8>)> {
        std::mem::take(&mut self.lock().out)
    }

    /// An answer came. (To a question nobody asked: nothing.)
    pub(crate) fn answered(&self, id: u32, answer: Answer) {
        if let Some(place) = self.lock().waiting.get_mut(&id) {
            *place = Some(answer);
        }
        self.0 .1.notify_all();
    }

    pub(crate) fn set_up(&self, up: bool) {
        self.lock().up = up;
        self.0 .1.notify_all();
    }

    /// Waits until somebody is at the other end, or the document is closed.
    pub(crate) fn wait(&self, most: Duration) {
        // drop: somebody came, the document was closed or the time is over, and the next question finds out which
        let _ = self.0 .1.wait_timeout_while(self.lock(), most, |l| !l.up && !l.closed);
    }

    pub(crate) fn close(&self) {
        self.lock().closed = true;
        self.0 .1.notify_all();
    }
}

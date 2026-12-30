//! The keeper as a program of its own, for the tests of the store's side. Each question and each answer goes over in the bytes that the line
//! between the two programs has, and a test can end the program, start it anew, and break a connection in the middle of an answer.

use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::far::{Connects, Talks};
use super::keeper::Keeper;
use super::words::Question;

/// The program with the keys, and the line to it. A copy of it is the same program.
#[derive(Clone, Default)]
pub struct Apart(Arc<State>);

#[derive(Default)]
struct State {
    /// None: the program has ended, and init has not started it yet.
    runs: Mutex<Option<Arc<Keeper>>>,
    /// So many answers break off from now on.
    breaks: Mutex<u32>,
    /// The names of the questions that came.
    heard: Mutex<Vec<&'static str>>,
}

impl Apart {
    /// The program runs, with this keeper.
    pub fn starts(&self, keeper: Keeper) {
        *self.0.runs.lock().unwrap() = Some(Arc::new(keeper));
    }

    /// It is gone, and with it everything that was open.
    pub fn ends(&self) {
        *self.0.runs.lock().unwrap() = None;
    }

    /// The next `answers` break off in the middle.
    pub fn breaks_off(&self, answers: u32) {
        *self.0.breaks.lock().unwrap() = answers;
    }

    /// The names of the questions that came since the last call.
    pub fn heard(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.0.heard.lock().unwrap())
    }

    /// The bytes that come back for the bytes of one question. The program does what it was asked for also when the answer breaks off.
    fn answers(&self, asked: &[u8]) -> Vec<u8> {
        let Some(keeper) = self.0.runs.lock().unwrap().clone() else {
            return Vec::new();
        };
        let (length, text) = asked.split_at(4);
        let length = u32::from_be_bytes(length.try_into().unwrap());
        assert_eq!(usize::try_from(length).unwrap(), text.len());
        let question: Question = serde_json::from_slice(text).unwrap();
        self.0.heard.lock().unwrap().push(question.name());
        let answer = question.answered_by(&keeper).unwrap();
        let length = u32::try_from(answer.len()).unwrap().to_be_bytes();
        let mut answer = [&length[..], &answer].concat();
        let mut breaks = self.0.breaks.lock().unwrap();
        if *breaks > 0 {
            *breaks -= 1;
            answer.truncate(answer.len() / 2);
        }
        answer
    }
}

impl Connects for Apart {
    fn connect(&self, _within: Duration) -> io::Result<Box<dyn Talks>> {
        Ok(Box::new(Wire {
            program: self.clone(),
            asked: Vec::new(),
            answer: None,
        }))
    }
}

/// The connection of one question.
struct Wire {
    program: Apart,
    asked: Vec<u8>,
    answer: Option<io::Cursor<Vec<u8>>>,
}

impl Write for Wire {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.asked.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for Wire {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        let (program, asked) = (&self.program, &self.asked);
        let answer = || io::Cursor::new(program.answers(asked));
        self.answer.get_or_insert_with(answer).read(to)
    }
}

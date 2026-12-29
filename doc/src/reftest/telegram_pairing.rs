//! Who may talk to the developer's Telegram bot.
//!
//! What the bot hears goes to an agent that edits and commits in the developer's folder, and
//! everybody on Telegram can write to a bot. So a message counts only when it comes from the one
//! person the bot is paired with, in the private chat with the bot, and the pairing needs the
//! code that `azul-doc telegram-setup` shows in the terminal.
//!
//! Example: the terminal shows 402913. The developer opens the link with that code, or sends the
//! six digits. Somebody else who writes "/start" in that minute is not paired.

use std::fmt;

use azlin_crypto::Rng;
use serde_derive::{Deserialize, Serialize};
use serde_json::Value;

/// The number of one person on Telegram, which is also the number of the private chat with them.
/// Groups and channels have numbers below zero and are refused: every member could write there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "i64", into = "i64")]
pub struct PersonId(i64);

/// The number names a group, a channel or nobody.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotOnePerson(pub i64);

impl fmt::Display for NotOnePerson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "chat {} is not the private chat of one person; run: azul-doc telegram-setup",
            self.0
        )
    }
}

impl TryFrom<i64> for PersonId {
    type Error = NotOnePerson;
    fn try_from(number: i64) -> Result<Self, NotOnePerson> {
        if number > 0 {
            Ok(Self(number))
        } else {
            Err(NotOnePerson(number))
        }
    }
}

impl From<PersonId> for i64 {
    fn from(person: PersonId) -> i64 {
        person.0
    }
}

impl fmt::Display for PersonId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A text that one person wrote to the bot in the private chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub from: PersonId,
    /// The first name as the sender chose it, without control characters.
    pub name: String,
    pub text: String,
}

/// The texts of one `getUpdates` answer, oldest first, and where the next question goes on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heard {
    pub said: Vec<Said>,
    pub next_offset: i64,
}

/// Reads a `getUpdates` answer. Messages in groups and messages without a text are left out.
pub fn read_updates(answer: &Value, offset: i64) -> Result<Heard, String> {
    if answer.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err(format!("telegram api not ok: {answer}"));
    }
    let updates = answer
        .get("result")
        .and_then(Value::as_array)
        .ok_or("telegram getUpdates: the answer has no list of messages")?;
    let mut heard = Heard {
        said: Vec::new(),
        next_offset: offset,
    };
    for update in updates {
        if let Some(id) = update.get("update_id").and_then(Value::as_i64) {
            heard.next_offset = heard.next_offset.max(id.saturating_add(1));
        }
        heard.said.extend(private_text(update));
    }
    Ok(heard)
}

fn private_text(update: &Value) -> Option<Said> {
    let message = update.get("message")?;
    if message.pointer("/chat/type")?.as_str()? != "private" {
        return None;
    }
    let chat = message.pointer("/chat/id")?.as_i64()?;
    let from = message.pointer("/from/id")?.as_i64()?;
    if chat != from {
        return None;
    }
    let name = message
        .pointer("/from/first_name")
        .and_then(Value::as_str)
        .unwrap_or("?");
    Some(Said {
        from: PersonId::try_from(from).ok()?,
        name: name.chars().filter(|c| !c.is_control()).take(64).collect(),
        text: message.get("text")?.as_str()?.to_string(),
    })
}

/// How many wrong codes end the setup. Six digits and five tries: one guess in 200,000 is right.
const TRIES: u8 = 5;

/// The code that the terminal shows and the phone sends back.
pub struct Pairing {
    code: String,
    tries_left: u8,
}

/// What a text means for the pairing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairStep {
    /// The code is right: the sender sees the terminal.
    Paired,
    /// Not a code, for example a plain "/start". The setup goes on waiting.
    NoCode,
    /// A wrong code. The setup goes on waiting.
    WrongCode { tries_left: u8 },
    /// The last try was wrong. The setup ends; the next one has another code.
    TooManyWrong,
}

impl Pairing {
    /// A new code from the random source.
    pub fn new(rng: &mut impl Rng) -> Result<Self, String> {
        let mut bytes = [0u8; 8];
        rng.fill(&mut bytes)
            .map_err(|_| "the system gives no random numbers for the pairing code".to_string())?;
        let code = format!("{:06}", u64::from_le_bytes(bytes) % 1_000_000);
        Ok(Self {
            code,
            tries_left: TRIES,
        })
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    /// Takes a text: the six digits alone, or "/start 402913", which the link sends.
    pub fn hear(&mut self, text: &str) -> PairStep {
        let text = text.trim();
        let digits = text.strip_prefix("/start").unwrap_or(text).trim();
        if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return PairStep::NoCode;
        }
        if self.tries_left == 0 {
            return PairStep::TooManyWrong;
        }
        if digits == self.code {
            return PairStep::Paired;
        }
        self.tries_left -= 1;
        match self.tries_left {
            0 => PairStep::TooManyWrong,
            tries_left => PairStep::WrongCode { tries_left },
        }
    }
}

#[cfg(test)]
#[path = "telegram_pairing_test.rs"]
mod telegram_pairing_test;

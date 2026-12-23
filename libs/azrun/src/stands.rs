//! How an app stood when a request of it was not answered by the app.
//!
//! The runner says it in the header `X-Azrun-Refusal`, and a server says it to the one that passed it the request. The words are made here and
//! read here: a word that a reader does not know is [`Stands::NotKnown`], and never one that sounds good or final.

/// How the app of a request stood.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stands {
    /// It runs: the request was turned away for another reason (its body, a full queue, an answer that broke off).
    Started,
    /// It is on its way: the same request is good in a moment.
    Starting,
    /// It waits for the setup of its site, and no visitor reaches it before.
    Unset,
    /// It was stopped, or gives way to another version.
    Stopped,
    /// It did not start, and nobody is starting it now.
    Failed,
    /// Nobody can say: the runner gave no answer, knows no such site or version, or said a word of another version.
    NotKnown,
}

impl Stands {
    pub const ALL: [Stands; 6] = [Stands::Started, Stands::Starting, Stands::Unset, Stands::Stopped, Stands::Failed, Stands::NotKnown];

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Stands::Started => "started",
            Stands::Starting => "starting",
            Stands::Unset => "unset",
            Stands::Stopped => "stopped",
            Stands::Failed => "failed",
            Stands::NotKnown => "not-known",
        }
    }

    pub fn of_word(word: &str) -> Stands {
        Stands::ALL.into_iter().find(|stands| stands.word() == word.trim()).unwrap_or(Stands::NotKnown)
    }
}

#[cfg(test)]
#[path = "stands_test.rs"]
mod tests;

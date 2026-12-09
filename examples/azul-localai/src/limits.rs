//! What is capped, and the note that says so. Nothing in this crate crashes on a large input: it cuts, and tells.
//!
//! The numbers are realistic ceilings for a phone-class device with a 0.6B to 4B model. A person can raise or lower
//! them all with [`Limits::scaled`] (a setting, 1 to 8 times).

/// A cut that was made: the l10n key of what was capped, how much was asked and how much was used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Note {
    /// `ai-limit-*`: the app speaks it ("a mail was cut to the first 12000 characters").
    pub key: &'static str,
    pub asked: u64,
    pub used: u64,
}

/// The ceilings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Characters of a mail the sorter reads (subject and body).
    pub mail_chars: usize,
    /// Tokens of the text a Kev question sees: the model was trained on 384.
    pub kev_state_tokens: usize,
    /// Tokens of one Kev sequence, the text and the longest question together.
    pub kev_sequence_tokens: usize,
    /// Questions asked about one mail in one pass.
    pub questions: usize,
    /// Mails one sorting pass takes up; the rest waits for the next pass.
    pub batch_mails: usize,
    /// Verdicts kept in the cache; the oldest are dropped.
    pub cache_entries: usize,
    /// Lines of a transcript one summary reads.
    pub transcript_lines: usize,
    /// Characters of a transcript one summary reads.
    pub transcript_chars: usize,
    /// Words of one chunk of a transcript. Each turn counts 8 words more for its label (time, name).
    pub chunk_words: usize,
    /// Tokens a model may write for one chunk's notes.
    pub notes_tokens: usize,
    /// Tokens a model may write for the merged summary.
    pub summary_tokens: usize,
    /// Chunks of one meeting: a longer one is summarised in several parts.
    pub chunks: usize,
}

impl Limits {
    /// The defaults.
    pub const DEFAULT: Limits = Limits {
        mail_chars: 12_000,
        kev_state_tokens: 384,
        kev_sequence_tokens: 1024,
        questions: 32,
        batch_mails: 20_000,
        cache_entries: 200_000,
        transcript_lines: 100_000,
        transcript_chars: 4_000_000,
        chunk_words: 1800,
        notes_tokens: 350,
        summary_tokens: 450,
        chunks: 48,
    };

    /// The same ceilings, `factor` times as large (1 to 8; anything else is capped). The model-trained sizes stay.
    #[must_use]
    pub fn scaled(factor: u32) -> Limits {
        let f = factor.clamp(1, 8) as usize;
        let d = Limits::DEFAULT;
        Limits {
            mail_chars: d.mail_chars * f,
            batch_mails: d.batch_mails * f,
            cache_entries: d.cache_entries * f,
            transcript_lines: d.transcript_lines * f,
            transcript_chars: d.transcript_chars * f,
            chunks: d.chunks * f,
            ..d
        }
    }
}

impl Default for Limits {
    fn default() -> Self {
        Limits::DEFAULT
    }
}

/// `asked` limited to `max`; the note says what was cut, when something was.
#[must_use]
pub fn cap(key: &'static str, asked: usize, max: usize) -> (usize, Option<Note>) {
    if asked > max {
        (max, Some(Note { key, asked: asked as u64, used: max as u64 }))
    } else {
        (asked, None)
    }
}

/// `text` cut to `max` characters at a character boundary.
#[must_use]
pub fn cap_chars<'a>(key: &'static str, text: &'a str, max: usize) -> (&'a str, Option<Note>) {
    match text.char_indices().nth(max) {
        Some((at, _)) => (&text[..at], Some(Note { key, asked: text.chars().count() as u64, used: max as u64 })),
        None => (text, None),
    }
}

/// What a phone is taken to have free for a model, megabytes: it is enough for the Kev classifier (700) and the 0.6B writer (1,800), and
/// not for the 1.7B writer (3,400) or the 4B one (7,200), which then show the warning. The page cannot read a phone's free memory, and
/// says that it promises nothing for phones.
pub const PHONE_MODEL_BUDGET_MB: u64 = 3072;

/// Whether a device has less free memory than a model needs: a note when it has. The page then warns and keeps the model on the list
/// with its buttons. `ram_mb` already holds the margin (10 percent over the measured peak), so nothing is kept back here.
#[must_use]
pub fn ram_short(ram_mb: u32, available_mb: u64) -> Option<Note> {
    (u64::from(ram_mb) > available_mb).then_some(Note { key: "ai-limit-ram", asked: u64::from(ram_mb), used: available_mb })
}

/// Whether a model of `ram_mb` fits next to what the device has free, keeping a quarter of it for the app: a note when it does not.
/// The page uses [`ram_short`], which keeps nothing back.
#[must_use]
pub fn ram_fits(ram_mb: u32, available_mb: u64) -> Option<Note> {
    // The model and the app together: keep a quarter of what is free for the app.
    let usable = available_mb - available_mb / 4;
    (u64::from(ram_mb) > usable).then_some(Note { key: "ai-limit-ram", asked: u64::from(ram_mb), used: usable })
}

#[cfg(test)]
#[path = "limits_test.rs"]
mod limits_test;

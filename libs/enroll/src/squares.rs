//! A long row of bytes as a row of short lines, one for each square that a camera reads.
//!
//! Example: the public keys of a device have about 4,300 bytes, and a square that a phone reads easily holds 330
//! letters. So the laptop shows 18 squares, one after the other, again and again. The phone takes them in any order
//! and says "11 of 18". Somebody without a camera copies all lines as one text.
//!
//! ```text
//! azlin-device:1:9f3c01aa:4:18:<the fourth part, base64url>
//! ```
//!
//! The word in front says what the bytes are. The eight digits are the beginning of the hash over all bytes: parts
//! of two computers that stand side by side are never put together, and a part that was read wrongly is noticed.
//! They are no protection against somebody who makes a code on purpose. For that the two people compare six words.

use azlin_seams::hash48;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};

/// The domain of the hash whose beginning stands in each line.
///
/// Implements planning/architecture.md section 2.5 (each hash has a domain of its own).
///
/// Caller: `cut`, `Reader`.
pub const SQUARES_DOMAIN: &str = "azlin-squares-v1";

/// The letters of one part. A line with it fits into a square of 73 by 73 points (version 14, level M).
///
/// Implements planning/architecture.md section 7.4 (the new device shows a QR code).
///
/// Caller: `cut`, `Reader`.
pub const PART: usize = 320;

/// The most squares of one row: at four squares in a second nobody holds a phone still for longer than that.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: `cut`, `Reader`.
pub const MOST_SQUARES: usize = 64;

/// The most bytes that a row of squares holds: four letters stand for three bytes.
///
/// Implements planning/architecture.md section 1.4 rule 4.
///
/// Caller: `cut`.
pub const MOST_BYTES: usize = PART * MOST_SQUARES / 4 * 3;

/// The version of the form of a line.
const FORM: &str = "1";

/// The digits of the hash in a line.
const MARK: usize = 8;

/// The longest line, with the word, the numbers and the colons.
const LINE_MOST: usize = PART + 64;

/// What the bytes behind a row of squares are.
///
/// Implements planning/architecture.md section 7.4.
///
/// Caller: `cut`, `Reader::new`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum What {
    /// The public keys of a new device, see [`crate::join_code::JoinCode`].
    Device,
    /// The answer of somebody who was invited: his invitation and the public keys that he has made.
    Person,
    /// What the one who invited him sends back: the signature that lets him in.
    Welcome,
    /// An order for the log of the team that a second administrator signs beside the first one.
    Order,
    /// The same for the member list of a space: it names a new manager for a space that has lost its last one.
    SpaceOrder,
}

impl What {
    /// Every kind, each once.
    pub const ALL: [What; 5] = [
        What::Device,
        What::Person,
        What::Welcome,
        What::Order,
        What::SpaceOrder,
    ];

    /// The word in front of each line.
    pub const fn word(self) -> &'static str {
        match self {
            What::Device => "azlin-device",
            What::Person => "azlin-person",
            What::Welcome => "azlin-welcome",
            What::Order => "azlin-order",
            What::SpaceOrder => "azlin-space-order",
        }
    }
}

/// The bytes do not fit into a row of squares.
///
/// Implements planning/architecture.md section 1.4 rule 4.
///
/// Caller: `cut`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{bytes} bytes are too many for {MOST_SQUARES} squares")]
pub struct TooLong {
    /// How many there are.
    pub bytes: usize,
}

/// The first digits of the hash over the bytes.
fn mark_of(what: What, bytes: &[u8]) -> String {
    let hash = hash48(SQUARES_DOMAIN, &[what.word().as_bytes(), bytes]);
    hash.as_bytes()
        .iter()
        .take(MARK / 2)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The lines for `bytes`, one for each square, in order. Joined with line breaks they are the text to copy.
///
/// Implements planning/architecture.md section 7.4.
///
/// # Errors
///
/// More than [`MOST_BYTES`].
///
/// Caller: `JoinCode::squares`.
pub fn cut(what: What, bytes: &[u8]) -> Result<Vec<String>, TooLong> {
    if bytes.len() > MOST_BYTES {
        return Err(TooLong { bytes: bytes.len() });
    }
    let mark = mark_of(what, bytes);
    let mut rest = URL_SAFE_NO_PAD.encode(bytes);
    let of = rest.len().div_ceil(PART).max(1);
    let mut lines = Vec::with_capacity(of);
    for number in 1..=of {
        // The letters of base64url have one byte each, so every place is between two letters.
        let after = rest.split_off(rest.len().min(PART));
        lines.push(format!(
            "{}:{FORM}:{mark}:{number}:{of}:{rest}",
            what.word()
        ));
        rest = after;
    }
    Ok(lines)
}

/// Why a text is no row of squares.
///
/// Implements planning/architecture.md section 7.4.
///
/// Caller: `read_text`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoRow {
    /// One of the lines is no square of ours.
    #[error(transparent)]
    Square(#[from] NoSquare),
    /// Squares are missing.
    #[error("{have} of {of} squares are there")]
    Parts {
        /// How many are there.
        have: usize,
        /// How many there are.
        of: usize,
    },
    /// There is no line at all.
    #[error("there is no code in this text")]
    Empty,
}

/// Reads a text that has all lines of one row, in any order. Empty lines between them do no harm.
///
/// Example: Bob has copied his 37 lines into a mail, and Anna pastes them into her window.
///
/// Implements planning/architecture.md section 7.4.
///
/// # Errors
///
/// A line is none of ours, or lines are missing.
///
/// Caller: `JoinCode::from_text`, the answer of an invited person and what he gets back (`azlin-client`, `enroll`).
pub fn read_text(what: What, text: &str) -> Result<Vec<u8>, NoRow> {
    let mut reader = Reader::new(what);
    let mut missing = NoRow::Empty;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        match reader.take(line)? {
            Taken::All(bytes) => return Ok(bytes),
            Taken::More { have, of } => missing = NoRow::Parts { have, of },
        }
    }
    Err(missing)
}

/// Why a line is none of the squares that are read here.
///
/// A camera sees many squares that are not ours, for example the one on a parcel. Nothing of what was read before is
/// lost by any of these.
///
/// Implements planning/architecture.md section 7.4.
///
/// Caller: `Reader::take`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoSquare {
    /// It does not begin with our word.
    #[error("this square is something else")]
    SomethingElse,
    /// It begins with our word and has a form that this version does not know.
    #[error("this square was made by a newer version")]
    Newer,
    /// Our word and form, and then something that `cut` does not write.
    #[error("this square is damaged")]
    Damaged,
    /// All parts are there and are not what was cut. The reading begins again.
    #[error("the squares were read wrongly")]
    ReadWrongly,
}

/// What a line brought.
///
/// Implements planning/architecture.md section 7.4.
///
/// Caller: `Reader::take`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Taken {
    /// Parts are missing. The screen shows "11 of 18".
    More {
        /// How many are there.
        have: usize,
        /// How many there are.
        of: usize,
    },
    /// The bytes.
    All(Vec<u8>),
}

/// The parts of one row, as far as they were seen.
#[derive(Clone, Debug)]
struct Row {
    mark: String,
    /// One place for each square; `None` until it was seen.
    parts: Vec<Option<String>>,
}

/// One line, read.
struct Line<'a> {
    mark: &'a str,
    place: usize,
    of: usize,
    part: &'a str,
}

/// Puts the squares of one row together, in any order and however often each is seen.
///
/// Implements planning/architecture.md section 7.4 (an existing device scans it).
///
/// Caller: `JoinCode::from_text`; the camera of an app.
#[derive(Clone, Debug)]
pub struct Reader {
    what: What,
    row: Option<Row>,
}

impl Reader {
    /// A reader that has seen nothing.
    pub const fn new(what: What) -> Reader {
        Reader { what, row: None }
    }

    /// Takes one line. A square of another row takes the place of what was read so far: the person has turned the
    /// camera to another computer.
    ///
    /// # Errors
    ///
    /// The line is none of ours, or the parts do not fit together.
    pub fn take(&mut self, line: &str) -> Result<Taken, NoSquare> {
        let line = read_line(self.what, line)?;
        let mut row = match self.row.take() {
            Some(row) if row.mark == line.mark && row.parts.len() == line.of => row,
            _ => Row {
                mark: line.mark.to_owned(),
                parts: vec![None; line.of],
            },
        };
        if let Some(place) = row.parts.get_mut(line.place) {
            *place = Some(line.part.to_owned());
        }
        let have = row.parts.iter().flatten().count();
        if have < line.of {
            self.row = Some(row);
            return Ok(Taken::More { have, of: line.of });
        }
        let letters: String = row.parts.into_iter().flatten().collect();
        let bytes = URL_SAFE_NO_PAD
            .decode(letters)
            .map_err(|_| NoSquare::ReadWrongly)?;
        if mark_of(self.what, &bytes) == row.mark {
            Ok(Taken::All(bytes))
        } else {
            Err(NoSquare::ReadWrongly)
        }
    }
}

/// The number of a square or of all squares: digits as `cut` writes them, from 1 to [`MOST_SQUARES`].
fn number(text: &str) -> Result<usize, NoSquare> {
    let number: usize = text.parse().map_err(|_| NoSquare::Damaged)?;
    let as_written = number.to_string() == text;
    if as_written && (1..=MOST_SQUARES).contains(&number) {
        Ok(number)
    } else {
        Err(NoSquare::Damaged)
    }
}

fn read_line(what: What, line: &str) -> Result<Line<'_>, NoSquare> {
    let line = line.trim();
    let rest = line
        .strip_prefix(what.word())
        .and_then(|rest| rest.strip_prefix(':'))
        .ok_or(NoSquare::SomethingElse)?;
    let (form, rest) = rest.split_once(':').ok_or(NoSquare::Damaged)?;
    if form != FORM {
        return Err(NoSquare::Newer);
    }
    if line.len() > LINE_MOST {
        return Err(NoSquare::Damaged);
    }
    let mut fields = rest.split(':');
    let (Some(mark), Some(place), Some(of), Some(part), None) = (
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
    ) else {
        return Err(NoSquare::Damaged);
    };
    let (place, of) = (number(place)?, number(of)?);
    // Every part is full but the last one, so nobody can hide a second way to write the same bytes.
    let fits = if place < of {
        part.len() == PART
    } else {
        part.len() <= PART && (of == 1 || !part.is_empty())
    };
    let digits = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    if place > of || !fits || mark.len() != MARK || !mark.bytes().all(digits) {
        return Err(NoSquare::Damaged);
    }
    Ok(Line {
        mark,
        place: place - 1,
        of,
        part,
    })
}

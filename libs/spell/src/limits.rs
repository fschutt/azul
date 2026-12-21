//! Every cap of the crate. A file or a text past one is refused or left alone; nothing ends the program.

use std::time::Duration;

/// The `.aff` file, bytes.
pub const AFF_BYTES: usize = 8 * 1024 * 1024;
/// The `.dic` file, bytes.
pub const DIC_BYTES: usize = 48 * 1024 * 1024;
/// The compiled file, bytes.
pub const COMPILED_BYTES: usize = 128 * 1024 * 1024;
/// Affix rules of one dictionary, prefixes and suffixes together.
pub const AFFIX_RULES: usize = 100_000;
/// Letters one affix strips or adds.
pub const AFFIX_CHARS: usize = 100;
/// Places of one affix condition (`[^aeiou]y` has two).
pub const CONDITION_PLACES: usize = 32;
/// Letters inside one pair of brackets of a condition.
pub const CONDITION_LETTERS: usize = 256;
/// Different flags of one dictionary.
pub const FLAGS: usize = 65_000;
/// Flags of one word.
pub const FLAGS_PER_WORD: usize = 1_000;
/// Different sets of flags of one dictionary.
pub const FLAG_SETS: usize = 65_000;
/// Entries of the `.dic` file.
pub const ENTRIES: usize = 2_000_000;
/// Entries with the same word.
pub const HOMONYMS: usize = 200;
/// Letters of a word. A longer one is not checked.
pub const WORD_CHARS: usize = 100;
/// Bytes of a word in the compiled file.
pub const WORD_BYTES: usize = 255;
/// Rows of `REP`, `ICONV`, `OCONV`, and groups of `MAP`, each.
pub const TABLE_ROWS: usize = 10_000;
/// Letters of one cell of these tables.
pub const TABLE_CHARS: usize = 100;
/// Members of one `MAP` group.
pub const MAP_MEMBERS: usize = 200;
/// `BREAK`, `COMPOUNDRULE` and `CHECKCOMPOUNDPATTERN` rows, each.
pub const PATTERNS: usize = 200;
/// Elements of one `COMPOUNDRULE`.
pub const RULE_ELEMENTS: usize = 64;
/// The greatest `COMPOUNDWORDMAX` that is read. Without that line only the length of the word limits its parts.
pub const COMPOUND_PARTS: usize = 16;
/// Looks into the dictionary for one word. A word that needs more is not judged ([`crate::Verdict::Unsure`]).
pub const STEPS_PER_WORD: u32 = 20_000;
/// Notes a report keeps.
pub const REPORT_NOTES: usize = 100;
/// `ss` pairs of a word in capitals that are tried as a sharp s.
pub const SHARP_PAIRS: usize = 5;
/// Bytes of one paragraph that are checked; the text behind them is not.
pub const PARAGRAPH_BYTES: usize = 256 * 1024;
/// Time one check of a paragraph gives to new words, as long as the session is not told another: the next call goes on.
pub const CHECK_TIME: Duration = Duration::from_millis(20);
/// Marks of one paragraph.
pub const PARAGRAPH_MARKS: usize = 5_000;
/// Paragraphs a session remembers before it forgets them all.
pub const PARAGRAPHS: usize = 100_000;
/// Verdicts a session remembers before it forgets them all, at the next paragraph that is new.
pub const SESSION_WORDS: usize = 50_000;
/// The same for a paragraph that was checked before. More than the longest one can need ([`PARAGRAPH_BYTES`]).
pub const SESSION_WORDS_MOST: usize = 400_000;
/// Languages of one session.
pub const LANGUAGES: usize = 8;
/// Words of a personal list, the removed ones included.
pub const PERSONAL_WORDS: usize = 50_000;
/// Bytes of the file of a personal list.
pub const PERSONAL_BYTES: usize = 8 * 1024 * 1024;
/// Letters of a word that gets suggestions.
pub const SUGGEST_CHARS: usize = 60;
/// Looks into the dictionary for one candidate of a suggestion.
pub const STEPS_PER_CANDIDATE: u32 = 3_000;
/// Words of the dictionary whose forms are compared when no small mistake explains a word.
pub const SUGGEST_ROOTS: usize = 24;

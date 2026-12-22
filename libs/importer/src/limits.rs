//! The limits of an import. An export file is somebody else's input: every number in it is checked against one of these before memory or
//! disk is spent on it, and what is over a limit is named in the report, never cut silently.

/// The most entries of all picked archives together.
pub const MAX_ENTRIES: usize = 400_000;
/// The longest path of an entry, in bytes, and the deepest.
pub const MAX_PATH_BYTES: usize = 1024;
pub const MAX_PATH_DEPTH: usize = 40;
/// An archive that says it unpacks to more than [`BOMB_FLOOR`] AND to more than [`BOMB_RATIO`] times its own size is refused: text packs
/// 5 to 20 times, a zip bomb packs a thousand times and more.
pub const BOMB_FLOOR: u64 = 1 << 30;
pub const BOMB_RATIO: u64 = 200;
/// The room that stays free on the disk.
pub const KEEP_FREE: u64 = 1 << 30;
/// The archives inside an archive that are opened (Notion packs its export into parts), and what one may weigh.
pub const MAX_NESTED: usize = 64;
pub const MAX_NESTED_BYTES: u64 = 8 << 30;

/// The most bytes of one file that is read as text (a Telegram history, a calendar).
pub const MAX_TEXT_BYTES: u64 = 256 << 20;
/// The most a JSON file may weigh in memory, in units of one plain value (about 32 bytes): a comma is one, a list five, an object twenty. A
/// value of two bytes takes 32 in memory and an object of eight 600, so the size alone does not bound what a file costs. This is about 320 MB,
/// or 500,000 objects; a board of 5,000 cards has about 60,000.
pub const MAX_JSON_WEIGHT: u64 = 10_000_000;
/// The same for a chat history, whose messages are read one by one and kept as text: 3 million objects.
pub const MAX_HISTORY_WEIGHT: u64 = 60_000_000;
/// The deepest nesting of a calendar file's components: an alarm in an event in a calendar is three.
pub const MAX_CALENDAR_DEPTH: usize = 16;
/// The most bytes of one small description file (a Keep note, a photo's information; a note of the extension with its pictures inside).
pub const MAX_SMALL_BYTES: u64 = 64 << 20;
/// The most text all notes of one import hold together: it is in memory until it is written.
pub const MAX_ALL_TEXT: u64 = 512 << 20;

/// What the apps read at most: AzNotes one note of 8 MiB and 20,000 notes; a page is cut into parts well below that.
pub const MAX_NOTE_BYTES: usize = 7 << 20;
pub const MAX_NOTES: usize = 20_000;
/// A page of a chat: a month, and at most this much text.
pub const CHAT_PAGE_BYTES: usize = 256 << 10;
pub const MAX_TASKS: usize = 50_000;
pub const MAX_CONTACTS: usize = 20_000;
/// AzCalendar imports at most this many events at once.
pub const MAX_EVENTS: usize = 5_000;
pub const MAX_FILES: usize = 300_000;

/// The files one part of the journal names (`run`).
pub const JOURNAL_PART: usize = 400;
/// The most bytes of a journal part that is read back.
pub const MAX_JOURNAL_BYTES: u64 = 4 << 20;
/// The most past imports that are listed.
pub const MAX_RUNS: usize = 50;
/// The most lines of the report the window shows; the report file has all of them.
pub const MAX_SHOWN_LINES: usize = 200;

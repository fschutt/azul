//! What a server may make this client hold, read or write. A server is somebody else's program: every
//! number it can choose has a cap here, and past the cap the answer is refused with a reason, never cut
//! short in silence.

/// The most bytes one answer may have (a listing, forty contacts with pictures).
pub const ANSWER_MAX: u64 = 32 * 1024 * 1024;
/// The most bytes one contact or event may have (a contact's picture is inside its text).
pub const RESOURCE_MAX: usize = 8 * 1024 * 1024;
/// The most XML nodes of one answer.
pub const XML_NODES_MAX: u32 = 2_000_000;
/// How deep the elements of an answer may be nested.
pub const XML_DEPTH_MAX: usize = 64;
/// The most entries one address book or calendar may have.
pub const ITEMS_MAX: usize = 100_000;
/// The most address books and calendars of one account.
pub const COLLECTIONS_MAX: usize = 500;
/// How many entries are asked for in one request.
pub const BATCH: usize = 40;
/// How many redirects are followed for one request.
pub const REDIRECTS_MAX: usize = 5;
/// The most pages of a sync answer a server may send one after another.
pub const PAGES_MAX: usize = 5_000;
/// The longest address of an entry.
pub const HREF_MAX: usize = 4_096;
/// The longest entity tag.
pub const ETAG_MAX: usize = 1_024;
/// The longest sync token.
pub const TOKEN_MAX: usize = 16 * 1024;
/// The longest name of an address book or a calendar, in characters.
pub const NAME_MAX: usize = 200;
/// The most lines (unfolded) of one contact or event.
pub const LINES_MAX: usize = 100_000;
/// How deep the components of a text may be nested (an alarm in an event in a calendar is three).
pub const DEPTH_MAX: usize = 8;
/// The most separate dates one series is shown with (a series no rule of the app can say).
pub const OCCURRENCES_MAX: usize = 1_000;
/// The most changed occurrences of one series that are read.
pub const OVERRIDES_MAX: usize = 10_000;
/// How many days back from the end of the calendar's window the dates of the series of one entry are worked out, all
/// its events together: a hundred years of one that is every day.
pub const SERIES_DAYS_MAX: i64 = 40_000;
/// The most events with another UID in one entry that are shown (the rule of CalDAV is none).
pub const OTHER_EVENTS_MAX: usize = 50;
/// The most changes of its clocks a zone may bring (two a year since 1601 are a thousand).
pub const ZONE_CHANGES_MAX: usize = 5_000;
/// The most zones with rules of their own one entry may bring.
pub const ZONES_MAX: usize = 50;
/// The longest name of a zone that is looked up.
pub const ZONE_NAME_MAX: usize = 255;
/// The longest repeat rule that is followed, in bytes.
pub const RULE_MAX: usize = 1_000;
/// The most bytes the words of one entry may take when its dates are shown one by one (each date has them all).
pub const SHOWN_BYTES_MAX: usize = 16 * 1024 * 1024;
/// The most labels one line may have (`item1.X-ABLabel`).
pub const LABELS_MAX: usize = 10;
/// The most bytes the values of lists (`CATEGORIES:a,b`) may take when each is compared on its own; past it a line is
/// compared as a whole.
pub const LIST_BYTES_MAX: usize = 4 * 1024 * 1024;
/// The most alarms of one event that are told apart by their place.
pub const ALARMS_MAX: usize = 100;
/// The most attributes one XML element may have.
pub const XML_ATTRS_MAX: usize = 200;
/// The longest a server may ask this client to wait before it asks again: one day.
pub const RETRY_AFTER_MAX_SECS: u64 = 86_400;

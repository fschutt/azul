//! The rules of the one search and command bar of every app (plain Rust, tested without libazul).
//!
//! The bar is row 3 of the Home tab. It has two modes and the text decides which one is on.
//!
//! - Search is the default. Text typed in the bar is searched for in the document.
//! - A `/` as the first character switches to command mode. A `/` later in the text is plain text.
//! - `//` at the start searches for text that begins with a slash.
//!
//! In search mode an app that offers it shows what the search found as a popover under the bar ([`Results`]): the best rows, the
//! page below still in view, and a last row that opens the whole list in the app's own view.
//!
//! In command mode the bar lists the commands that match what is typed. An app registers its commands as a static table of
//! [`Command`]. The kit adds `/help` and, when the app has a keys page, `/shortcuts`.
//!
//! This module holds no window code. [`BarState`] is what an app keeps for its bar. A key goes in through [`BarState::press`]
//! and comes out as an [`Effect`] the window code carries out. `crate::command_bar` (feature `azul`) builds the DOM.
//!
//! Registering commands, ten lines:
//!
//! ```
//! use azul_appkit::command_bar_rules::{Args, Command};
//!
//! pub static COMMANDS: [Command; 2] = [
//!     Command::new("bold", 0).icon("format_bold").title("app-cmd-bold").keys("Mod+B").keywords(&["strong"]),
//!     Command::new("goto", 1).icon("pin_drop").title("app-cmd-goto").args(Args::Required("<cell>")),
//! ];
//! assert!(azul_appkit::command_bar_rules::check(&COMMANDS).is_empty());
//! ```

use std::collections::BTreeMap;

/// The action number of the built-in `/help`. An app's own action numbers stay below [`FIRST_RESERVED_ACTION`].
pub const ACTION_HELP: usize = usize::MAX;
/// The action number of the built-in `/shortcuts`.
pub const ACTION_SHORTCUTS: usize = usize::MAX - 1;
/// The lowest action number the kit keeps for itself.
pub const FIRST_RESERVED_ACTION: usize = usize::MAX - 15;

/// Rows a popup list moves by on Page Up and Page Down.
pub const PAGE_ROWS: usize = 6;
/// How often the window tries to give the keyboard to the field after a rebuild.
pub const FOCUS_TICKS: u8 = 20;
/// The height of a popup row on a phone, px. A finger takes it.
pub const ROW_PX_PHONE: f32 = 44.0;
/// The height of a popup row on a desktop, px.
pub const ROW_PX_DESKTOP: f32 = 28.0;
/// The most rows the popup shows at once. Further rows scroll.
pub const VISIBLE_ROWS: f32 = 9.0;

/// The width of the popup: a phone's window less its margins, at most 520 px elsewhere.
#[must_use]
pub fn popup_width(window_width: f32, phone: bool) -> f32 {
    let window = if window_width.is_finite() && window_width > 0.0 { window_width } else { 360.0 };
    if phone {
        (window - 16.0).clamp(240.0, 560.0)
    } else {
        window.clamp(320.0, 520.0)
    }
}

/// The height of the popup: as much as the rows need, never more than the room the window measured (and one phone row at the least).
#[must_use]
pub fn popup_height(rows: usize, row_px: f32, room: Option<f32>) -> f32 {
    #[allow(clippy::cast_precision_loss)]
    let wanted = (rows as f32).clamp(1.0, VISIBLE_ROWS) * row_px + 8.0;
    match room {
        Some(room) => wanted.min(room.max(ROW_PX_PHONE)),
        None => wanted,
    }
}

/// The share of the window's height the popup covers at the most. The popup is a console that drops down from the bar, not a page of its
/// own: past half the window the page behind it is lost, and the list scrolls inside the popup instead.
pub const POPUP_MAX_SHARE: f32 = 0.5;

/// The room the popup may take, px: the room the window measured between the bar and the window's edge (or the keyboard's top edge,
/// `below_bar`), and never more than [`POPUP_MAX_SHARE`] of the window's height. One phone row is the least: a window with no room left
/// below the bar still shows a row, and the bar keeps a room it can state (a room of nothing is no measurement, [`BarState::set_room_px`]).
///
/// The keyboard is in `below_bar` already. A phone of 915 px with a keyboard of 336 px has 579 px above the keyboard, and the popup takes
/// at most 457 of them. A window height that is no number leaves the room as it was measured.
#[must_use]
pub fn popup_room(window_height: f32, below_bar: f32) -> f32 {
    let room = if window_height.is_finite() && window_height > 0.0 {
        below_bar.min(window_height * POPUP_MAX_SHARE)
    } else {
        below_bar
    };
    room.max(ROW_PX_PHONE)
}

/// The most rows of the results popover. The rest is behind the last row, "Show all".
pub const RESULT_ROWS: usize = 30;

/// One row of the results popover: an icon of the icon font, a name and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultRow {
    /// The icon's name in the icon font.
    pub icon: String,
    /// What the row is called.
    pub name: String,
    /// Where it is (a folder, a page): a line of dim text after the name.
    pub detail: String,
}

/// What a search found, as the app lists it for the popover.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Results {
    /// The best rows, best first, at most [`RESULT_ROWS`].
    pub rows: Vec<ResultRow>,
    /// How many the search found so far.
    pub total: usize,
    /// The search still runs: more may come.
    pub searching: bool,
}

/// The most characters of one line of the bar. A longer line is cut and the cut is reported.
pub const DEFAULT_MAX_CHARS: usize = 512;
/// The most commands one app registers. Further commands are not listed.
pub const DEFAULT_MAX_COMMANDS: usize = 1_000;
/// The most rows the popup lists. A longer list is cut and the cut is reported.
pub const DEFAULT_MAX_ROWS: usize = 100;
/// The most lines the history keeps.
pub const DEFAULT_MAX_HISTORY: usize = 500;

/// The caps of the bar. The defaults suit every app. A library job may set larger values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarLimits {
    /// The most characters of the typed line.
    pub max_chars: usize,
    /// The most commands that are listed.
    pub max_commands: usize,
    /// The most rows of the popup.
    pub max_rows: usize,
    /// The most lines of the history.
    pub max_history: usize,
}

impl Default for BarLimits {
    fn default() -> Self {
        Self {
            max_chars: DEFAULT_MAX_CHARS,
            max_commands: DEFAULT_MAX_COMMANDS,
            max_rows: DEFAULT_MAX_ROWS,
            max_history: DEFAULT_MAX_HISTORY,
        }
    }
}

/// What a command takes after its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Args {
    /// No argument. Text after the name is not an argument.
    None,
    /// An optional argument of free text. The hint is shown after the name (`<branch>`).
    Optional(&'static str),
    /// A required argument of free text. Enter without it completes the name and shows the hint.
    Required(&'static str),
    /// One of a few words. The popup lists them once the name and a space are typed.
    Choice(&'static [&'static str]),
}

impl Args {
    /// Whether text after the name belongs to the command.
    #[must_use]
    pub const fn takes_text(&self) -> bool {
        !matches!(self, Self::None)
    }

    /// The hint shown after the name, or an empty string.
    #[must_use]
    pub const fn hint(&self) -> &'static str {
        match self {
            Self::Optional(hint) | Self::Required(hint) => hint,
            Self::None | Self::Choice(_) => "",
        }
    }
}

/// One command of an app. An app keeps its commands in a static table.
///
/// The `action` is the app's own number for what the command runs. The ribbon button and the command use the same action,
/// so the two cannot drift apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Command {
    /// The name after the slash. Lower-case words, one space apart (`fill green`).
    pub name: &'static str,
    /// Other names that find the command (`quit` for `exit`).
    pub aliases: &'static [&'static str],
    /// Words that find the command without being a name (`strong` for `/bold`).
    pub keywords: &'static [&'static str],
    /// A Material icon name, or an empty string.
    pub icon: &'static str,
    /// The words shown for the command and its accessible name: a key of the app's resources, or plain words.
    pub title: &'static str,
    /// The keys of the shortcut as the app's shortcut table writes them (`Mod+B`), or an empty string.
    pub keys: &'static str,
    /// What the command takes after its name.
    pub args: Args,
    /// The app's number for what the command runs.
    pub action: usize,
}

impl Command {
    /// A command with `name` that runs the app's `action`.
    #[must_use]
    pub const fn new(name: &'static str, action: usize) -> Self {
        Self { name, aliases: &[], keywords: &[], icon: "", title: "", keys: "", args: Args::None, action }
    }

    /// The icon, a Material icon name.
    #[must_use]
    pub const fn icon(mut self, icon: &'static str) -> Self {
        self.icon = icon;
        self
    }

    /// The title, a key of the resources or plain words.
    #[must_use]
    pub const fn title(mut self, title: &'static str) -> Self {
        self.title = title;
        self
    }

    /// The keys of the shortcut.
    #[must_use]
    pub const fn keys(mut self, keys: &'static str) -> Self {
        self.keys = keys;
        self
    }

    /// The other names.
    #[must_use]
    pub const fn aliases(mut self, aliases: &'static [&'static str]) -> Self {
        self.aliases = aliases;
        self
    }

    /// The words that find the command.
    #[must_use]
    pub const fn keywords(mut self, keywords: &'static [&'static str]) -> Self {
        self.keywords = keywords;
        self
    }

    /// What the command takes after its name.
    #[must_use]
    pub const fn args(mut self, args: Args) -> Self {
        self.args = args;
        self
    }

    /// Whether the kit itself answers the command.
    #[must_use]
    pub const fn is_builtin(&self) -> bool {
        self.action >= FIRST_RESERVED_ACTION
    }
}

/// The commands the kit adds to every app.
pub static BUILTINS: [Command; 2] = [
    Command::new("help", ACTION_HELP).icon("help").title("kit-bar-help-title"),
    Command::new("shortcuts", ACTION_SHORTCUTS).icon("keyboard").title("kit-bar-shortcuts-title"),
];

/// What is wrong with a table of commands, one sentence each. An app's own test asserts that this is empty.
#[must_use]
pub fn check(commands: &[Command]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for command in commands.iter().chain(BUILTINS.iter()) {
        let names = std::iter::once(command.name).chain(command.aliases.iter().copied());
        for name in names {
            let folded = norm(name);
            if folded.is_empty() {
                problems.push(format!("a command of action {} has an empty name", command.action));
            } else if folded != name {
                problems.push(format!("the name {name:?} is not lower case with single spaces"));
            }
            if seen.contains(&folded) {
                problems.push(format!("the name {name:?} is used twice"));
            }
            seen.push(folded);
        }
    }
    for command in commands {
        if command.action >= FIRST_RESERVED_ACTION {
            problems.push(format!("the action of {:?} is reserved for the kit", command.name));
        }
    }
    problems
}

// ==== Text ====

/// `text` in lower case with accents off (`Ä` is `a`, `ß` is `ss`). Matching compares folded text.
#[must_use]
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        for lower in c.to_lowercase() {
            match base_letters(lower) {
                Some(base) => out.push_str(base),
                None => out.push(lower),
            }
        }
    }
    out
}

/// The unaccented letters of a lower-case accented one.
fn base_letters(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'ď' | 'đ' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' | 'ħ' => "h",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' => "s",
        'ţ' | 'ť' | 'ŧ' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ŵ' => "w",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        'ß' => "ss",
        'æ' => "ae",
        'œ' => "oe",
        _ => return None,
    })
}

/// [`fold`] with the words one space apart and no space at the ends.
#[must_use]
pub fn norm(text: &str) -> String {
    fold(text).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The text after the words of `name` in `typed`, when `typed` starts with them (case and accents aside).
fn after_name<'a>(typed: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = typed.trim_start();
    for word in name.split_whitespace() {
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        if fold(&rest[..end]) != fold(word) {
            return None;
        }
        rest = rest[end..].trim_start();
    }
    Some(rest.trim())
}

/// `text` cut to `max` characters. The second value says whether it was cut.
#[must_use]
pub fn cap_chars(text: &str, max: usize) -> (&str, bool) {
    match text.char_indices().nth(max) {
        Some((at, _)) => (&text[..at], true),
        None => (text, false),
    }
}

// ==== The line ====

/// What the first character of the line makes of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The text is searched for in the document.
    Search,
    /// The text names a command.
    Command,
}

/// What the text of the bar asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line<'a> {
    /// Nothing is typed.
    Empty,
    /// Text to search for. A leading `//` gives text that starts with one slash.
    Search(&'a str),
    /// A command line: everything after the slash, without leading spaces.
    Command(&'a str),
}

/// Reads the text of the bar. Only the very first character counts: a space before a slash makes it a search.
#[must_use]
pub fn parse(text: &str) -> Line<'_> {
    if text.is_empty() {
        return Line::Empty;
    }
    if text.starts_with("//") {
        // the second slash is the first character of the text to search for
        return Line::Search(&text[1..]);
    }
    match text.strip_prefix('/') {
        Some(rest) => Line::Command(rest.trim_start()),
        None => Line::Search(text),
    }
}

/// The mode the text puts the bar in.
#[must_use]
pub fn mode_of(text: &str) -> Mode {
    match parse(text) {
        Line::Command(_) => Mode::Command,
        Line::Empty | Line::Search(_) => Mode::Search,
    }
}

// ==== The commands the bar knows ====

/// The commands of the app and the built-ins, one list with one numbering.
#[derive(Debug, Clone, Copy)]
pub struct Registry<'a> {
    app: &'a [Command],
    shortcuts: bool,
    capped: bool,
}

impl<'a> Registry<'a> {
    /// The commands of the app (the first `max_commands` of them) and the built-ins. `/shortcuts` is listed when the app has a keys page.
    #[must_use]
    pub fn new(app: &'a [Command], shortcuts: bool, max_commands: usize) -> Self {
        let capped = app.len() > max_commands;
        Self { app: &app[..app.len().min(max_commands)], shortcuts, capped }
    }

    /// How many commands are listed.
    #[must_use]
    pub fn count(&self) -> usize {
        self.app.len() + if self.shortcuts { BUILTINS.len() } else { 1 }
    }

    /// Whether the app registered more commands than the cap lists.
    #[must_use]
    pub fn capped(&self) -> bool {
        self.capped
    }

    /// The command with this number.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<&'a Command> {
        if index < self.app.len() {
            return self.app.get(index);
        }
        let builtin = index - self.app.len();
        if index >= self.count() {
            return None;
        }
        BUILTINS.get(builtin)
    }
}

/// What the bar needs of the outside to rank, show and run commands: the words and the reasons are the window's.
pub struct Ctx<'a> {
    /// The commands.
    pub registry: Registry<'a>,
    /// The words of every command, by number (the title in the window's language).
    pub titles: Vec<String>,
    /// Why a command cannot run now, by number. `None` runs.
    pub reasons: Vec<Option<String>>,
}

impl<'a> Ctx<'a> {
    /// A context whose titles are the commands' own titles and whose commands all run. For tests and for apps without words.
    #[must_use]
    pub fn plain(registry: Registry<'a>) -> Self {
        let titles = (0..registry.count()).map(|i| registry.get(i).map(|c| c.title.to_string()).unwrap_or_default()).collect();
        Self { registry, titles, reasons: Vec::new() }
    }

    /// The title of the command with this number.
    #[must_use]
    pub fn title(&self, index: usize) -> &str {
        self.titles.get(index).map_or("", String::as_str)
    }

    /// Why the command with this number cannot run now.
    #[must_use]
    pub fn reason(&self, index: usize) -> Option<&str> {
        self.reasons.get(index).and_then(|r| r.as_deref())
    }
}

/// How well a command matches what is typed. A smaller value ranks higher.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rank {
    /// The name or an alias is what is typed, or what is typed starts with it and the command takes an argument.
    Exact,
    /// The name or an alias starts with what is typed.
    Name,
    /// A word of the name, or a keyword, starts with what is typed.
    Keyword,
    /// A word of the title starts with what is typed.
    Title,
    /// Nothing is typed: every command is listed.
    All,
}

/// One row of the popup: a command, or one choice of a command's argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    /// The number of the command in the [`Registry`].
    pub index: usize,
    /// How it matched.
    pub rank: Rank,
    /// The choice this row stands for, when it lists an argument's choices.
    pub choice: Option<usize>,
}

/// How a command's name or alias relates to `q`, which is [`norm`]alized.
fn name_rank(names: impl Iterator<Item = &'static str>, takes_text: bool, q: &str) -> Option<Rank> {
    let mut best: Option<Rank> = None;
    for name in names {
        let n = norm(name);
        let rank = if n == q || (takes_text && q.strip_prefix(n.as_str()).is_some_and(|rest| rest.starts_with(' '))) {
            Some(Rank::Exact)
        } else if n.starts_with(q) {
            Some(Rank::Name)
        } else {
            None
        };
        best = match (best, rank) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }
    best
}

/// Whether a word of `text`, or the words from it on, start with `q` (`q` is [`norm`]alized).
fn starts_a_word(text: &str, q: &str) -> bool {
    let n = norm(text);
    let words: Vec<&str> = n.split(' ').collect();
    (0..words.len()).any(|i| words[i..].join(" ").starts_with(q))
}

/// Whether a word of the name, or a keyword, starts with `q`.
fn keyword_hit(command: &Command, q: &str) -> bool {
    command.keywords.iter().any(|k| norm(k).starts_with(q))
        || std::iter::once(command.name).chain(command.aliases.iter().copied()).any(|name| starts_a_word(name, q))
}

/// The rank of one command for `q` (normalized), or `None` when it does not match.
fn rank_of(command: &Command, title: &str, q: &str) -> Option<Rank> {
    if q.is_empty() {
        return Some(Rank::All);
    }
    let names = std::iter::once(command.name).chain(command.aliases.iter().copied());
    if let Some(rank) = name_rank(names, command.args.takes_text(), q) {
        return Some(rank);
    }
    if keyword_hit(command, q) {
        return Some(Rank::Keyword);
    }
    starts_a_word(title, q).then_some(Rank::Title)
}

/// The rows for `typed` (the text after the slash): exact name, then name prefix, then keyword prefix, then a word of the title. Ties keep the
/// most used command first, then the order the app registered them in. A command with choices lists them once its name and a space
/// are typed.
#[must_use]
pub fn filter(ctx: &Ctx<'_>, typed: &str, used: &BTreeMap<String, u32>, max_rows: usize) -> Vec<Hit> {
    let q = norm(typed);
    let count_of = |index: usize| ctx.registry.get(index).map_or(0, |c| used.get(c.name).copied().unwrap_or(0));
    let mut hits: Vec<Hit> = Vec::new();
    for index in 0..ctx.registry.count() {
        let Some(command) = ctx.registry.get(index) else { continue };
        if let Args::Choice(choices) = command.args {
            if let Some(partial) = after_name(typed, command.name).filter(|_| typed.contains(char::is_whitespace)) {
                let partial = norm(partial);
                for (i, choice) in choices.iter().enumerate() {
                    if norm(choice).starts_with(&partial) {
                        hits.push(Hit { index, rank: Rank::Exact, choice: Some(i) });
                    }
                }
                continue;
            }
        }
        if let Some(rank) = rank_of(command, ctx.title(index), &q) {
            hits.push(Hit { index, rank, choice: None });
        }
    }
    hits.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| count_of(b.index).cmp(&count_of(a.index)))
            .then_with(|| a.index.cmp(&b.index))
            .then_with(|| a.choice.cmp(&b.choice))
    });
    hits.truncate(max_rows);
    hits
}

// ==== History ====

/// The lines run, oldest first, and a walk through them with up and down that keeps the line being typed when the walk began.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct History {
    entries: Vec<String>,
    limit: usize,
    cursor: Option<usize>,
    draft: String,
}

impl History {
    /// An empty history of at most `limit` lines.
    #[must_use]
    pub fn new(limit: usize) -> Self {
        Self { entries: Vec::new(), limit: limit.max(1), cursor: None, draft: String::new() }
    }

    /// The history kept in `text` (one line each, oldest first), its newest `limit` lines.
    #[must_use]
    pub fn from_text(text: &str, limit: usize) -> Self {
        let mut history = Self::new(limit);
        for line in text.lines() {
            history.push(line);
        }
        history
    }

    /// The text of the file: one line each, oldest first.
    #[must_use]
    pub fn to_text(&self) -> String {
        self.entries.iter().map(|line| format!("{line}\n")).collect()
    }

    /// The lines, oldest first.
    #[must_use]
    pub fn entries(&self) -> &[String] {
        &self.entries
    }

    /// `line` was run. It becomes the newest, once and not again right after itself, and the walk starts anew. A blank line is not kept.
    /// A line that starts with a space is not kept either, as in the shells: it may hold a secret.
    pub fn push(&mut self, line: &str) {
        self.cursor = None;
        self.draft.clear();
        if line.trim().is_empty() || line.starts_with(' ') {
            return;
        }
        let line = line.replace(['\n', '\r'], " ");
        if self.entries.last() == Some(&line) {
            return;
        }
        self.entries.push(line);
        let over = self.entries.len().saturating_sub(self.limit);
        self.entries.drain(..over);
    }

    /// Up: the line before the one shown, the newest at first. `typed` is kept as the draft. `None` when nothing is older.
    pub fn up(&mut self, typed: &str) -> Option<String> {
        let next = match self.cursor {
            None => {
                self.draft = typed.to_string();
                self.entries.len().checked_sub(1)?
            }
            Some(0) => return None,
            Some(at) => at - 1,
        };
        self.cursor = Some(next);
        self.entries.get(next).cloned()
    }

    /// Down: the line after the one shown, and past the newest what was typed before the walk. `None` when no walk is on.
    pub fn down(&mut self) -> Option<String> {
        let at = self.cursor?;
        if at + 1 < self.entries.len() {
            self.cursor = Some(at + 1);
            return self.entries.get(at + 1).cloned();
        }
        self.cursor = None;
        Some(std::mem::take(&mut self.draft))
    }

    /// The line was edited: the next up starts from the newest again.
    pub fn reset_walk(&mut self) {
        self.cursor = None;
    }

    /// Whether a walk is on.
    #[must_use]
    pub fn walking(&self) -> bool {
        self.cursor.is_some()
    }
}

// ==== The state ====

/// What the search in the document found: the number of matches and the one shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SearchStatus {
    /// How many matches there are.
    pub total: usize,
    /// The match shown, from 1. Zero when none is.
    pub current: usize,
}

impl SearchStatus {
    /// The text at the right of the bar: `3 / 12`. An empty string when nothing is searched.
    #[must_use]
    pub fn label(&self, searching: bool) -> String {
        if !searching || self.total == 0 {
            return String::new();
        }
        format!("{} / {}", self.current.clamp(1, self.total), self.total)
    }
}

/// The caps that were hit, each reported once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capped {
    /// The line was longer than the cap.
    Line,
    /// The app registered more commands than the cap.
    Commands,
    /// More rows matched than the popup shows.
    Rows,
}

/// A key the bar reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// Arrow up.
    Up,
    /// Arrow down.
    Down,
    /// Home.
    Home,
    /// End.
    End,
    /// Page up.
    PageUp,
    /// Page down.
    PageDown,
    /// Tab.
    Tab,
    /// Enter.
    Enter,
    /// Shift and Enter.
    ShiftEnter,
    /// Escape.
    Escape,
}

/// What the window code does after a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// The key is not the bar's. The field does what it does with it.
    Pass,
    /// The key was taken and nothing changes.
    Nothing,
    /// The popup or the highlight changed.
    Redraw,
    /// The text of the field becomes this one (a completion).
    Complete(String),
    /// The text of the field is emptied and the search in the document ends.
    Clear,
    /// The search goes to the next or the previous match.
    Step {
        /// Whether it goes forward.
        forward: bool,
    },
    /// The command with this number runs with these arguments.
    Run {
        /// The number of the command in the registry.
        index: usize,
        /// The text after the name, or the choice.
        args: String,
    },
    /// The keyboard goes back to the view.
    Blur,
    /// The row of the results popover was chosen: the app goes to it.
    OpenResult {
        /// The row, from 0.
        row: usize,
    },
    /// The whole list of results opens in the app's own view.
    ShowAll,
}

/// What the popup's window does after a key of its list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupKey {
    /// The key is not the list's.
    Ignore,
    /// The highlight moved: the popup is drawn again.
    Redraw,
    /// The key asks for more than the popup can do (a command runs). The effect waits in the bar's state for the main window and the
    /// popup is dismissed.
    Dismiss,
}

/// What an app keeps for its bar.
#[derive(Debug, Clone)]
pub struct BarState {
    text: String,
    hits: Vec<Hit>,
    highlight: usize,
    navigated: bool,
    closed: bool,
    message: Option<String>,
    search: SearchStatus,
    history: History,
    used: BTreeMap<String, u32>,
    limits: BarLimits,
    reported: [bool; 3],
    focus_ticks: u8,
    caret_due: bool,
    deferred: Option<Effect>,
    reopen: bool,
    room_px: Option<f32>,
    results_offered: bool,
    results_listed: usize,
    results_total: usize,
    results_closed: bool,
    result_row: usize,
}

impl Default for BarState {
    fn default() -> Self {
        Self::new(BarLimits::default())
    }
}

impl BarState {
    /// A bar with these caps.
    #[must_use]
    pub fn new(limits: BarLimits) -> Self {
        Self {
            text: String::new(),
            hits: Vec::new(),
            highlight: 0,
            navigated: false,
            closed: false,
            message: None,
            search: SearchStatus::default(),
            history: History::new(limits.max_history),
            used: BTreeMap::new(),
            limits,
            reported: [false; 3],
            focus_ticks: 0,
            caret_due: false,
            deferred: None,
            reopen: false,
            room_px: None,
            results_offered: false,
            results_listed: 0,
            results_total: 0,
            results_closed: false,
            result_row: 0,
        }
    }

    /// The caps.
    #[must_use]
    pub fn limits(&self) -> BarLimits {
        self.limits
    }

    /// The text of the field as the bar knows it.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The mode the text puts the bar in.
    #[must_use]
    pub fn mode(&self) -> Mode {
        mode_of(&self.text)
    }

    /// The text that is searched for. Empty in command mode.
    #[must_use]
    pub fn needle(&self) -> &str {
        match parse(&self.text) {
            Line::Search(text) => text,
            Line::Empty | Line::Command(_) => "",
        }
    }

    /// The rows of the popup.
    #[must_use]
    pub fn hits(&self) -> &[Hit] {
        &self.hits
    }

    /// The row that is highlighted.
    #[must_use]
    pub fn highlight(&self) -> usize {
        self.highlight
    }

    /// Whether the popup shows: the bar is in command mode and Escape has not closed it since the last change of the text.
    #[must_use]
    pub fn popup_open(&self) -> bool {
        self.mode() == Mode::Command && !self.closed
    }

    /// Whether the results popover shows: the app offers one for this search, the bar is in search mode with a word in it, and a press
    /// outside has not closed it since the last change of the text.
    #[must_use]
    pub fn results_open(&self) -> bool {
        self.results_offered && self.results_wanted()
    }

    /// Whether a results popover would show if the app offers one: the bar is in search mode with a word in it and a press outside has
    /// not closed it since the last change of the text.
    #[must_use]
    pub fn results_wanted(&self) -> bool {
        self.mode() == Mode::Search && !self.needle().is_empty() && !self.results_closed
    }

    /// The app lists what its search found: `listed` rows of `total`, and whether it offers the popover at all (`offered`: not while its
    /// own view shows the results). The highlight stays on its row as far as the rows reach.
    pub fn set_results(&mut self, listed: usize, total: usize, offered: bool) {
        self.results_offered = offered;
        self.results_listed = listed;
        self.results_total = total.max(listed);
        self.result_row = self.result_row.min(self.result_rows().saturating_sub(1));
    }

    /// The rows of the popover that can be chosen: the listed ones, and after them the row that opens the app's own view of the
    /// results (its columns, its filters). That row is there whenever something was found, so the view is one key away.
    #[must_use]
    pub fn result_rows(&self) -> usize {
        self.results_listed + usize::from(self.results_listed > 0)
    }

    /// The row of the results popover that is highlighted. The last row is "Show all".
    #[must_use]
    pub fn result_row(&self) -> usize {
        self.result_row
    }

    /// A row of the results popover was highlighted by the pointer.
    pub fn highlight_result(&mut self, row: usize) {
        if row < self.result_rows() {
            self.result_row = row;
        }
    }

    /// The text typed after the slash, or an empty string.
    #[must_use]
    pub fn typed(&self) -> &str {
        match parse(&self.text) {
            Line::Command(typed) => typed,
            Line::Empty | Line::Search(_) => "",
        }
    }

    /// The name that no command has, when a name is typed and nothing matches.
    #[must_use]
    pub fn unknown(&self) -> Option<&str> {
        let typed = self.typed().trim();
        (self.popup_open() && self.hits.is_empty() && !typed.is_empty()).then_some(typed)
    }

    /// The one-line message under the bar (a bad argument, the reason a command cannot run).
    #[must_use]
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    /// Shows a message under the bar until the text changes.
    pub fn say(&mut self, message: impl Into<String>) {
        self.message = Some(message.into());
    }

    /// What the search in the document found.
    #[must_use]
    pub fn search_status(&self) -> SearchStatus {
        self.search
    }

    /// The app reports what its search found.
    pub fn set_search_status(&mut self, status: SearchStatus) {
        self.search = status;
    }

    /// Whether the bar asked for the keyboard and the window has not given it yet.
    #[must_use]
    pub fn focus_wanted(&self) -> bool {
        self.focus_ticks > 0
    }

    /// The bar is to take the keyboard as soon as its field is on the page, and the caret goes behind the text.
    pub fn want_focus(&mut self) {
        self.focus_ticks = FOCUS_TICKS;
        self.caret_due = true;
    }

    /// The bar has the keyboard.
    pub fn focus_given(&mut self) {
        self.focus_ticks = 0;
    }

    /// The window tried and the field is not on the page yet. Returns whether it should try again.
    pub fn focus_tick(&mut self) -> bool {
        self.focus_ticks = self.focus_ticks.saturating_sub(1);
        self.focus_ticks > 0
    }

    /// The caret goes behind the text of the field when the window next has time (a completion put text into it).
    pub fn want_caret(&mut self) {
        self.caret_due = true;
    }

    /// Whether the caret is still to go behind the text.
    #[must_use]
    pub fn caret_due(&self) -> bool {
        self.caret_due
    }

    /// The caret is behind the text.
    pub fn caret_done(&mut self) {
        self.caret_due = false;
    }

    /// A key the popup's window took (a desktop's popup is a window of its own and the shell hands it the keys that move in a list)
    /// asks for something only the main window can do (run a command, put text into the field). The popup keeps it here and asks the
    /// engine to close it. The main window hears `Dismissed` and carries it out.
    pub fn defer(&mut self, effect: Effect) {
        self.deferred = Some(effect);
    }

    /// The effect the popup left for the main window, once.
    pub fn take_deferred(&mut self) -> Option<Effect> {
        self.deferred.take()
    }

    /// The effect the popup left said something (a bad argument, a reason, a hint) and the popup is closed: it comes back to show the
    /// line, after the window has seen it closed ([`Self::take_reopen`]).
    pub fn reopen_later(&mut self) {
        self.reopen = true;
    }

    /// Whether the popup is to come back now. Then it is open again and the answer is `false` until the next [`Self::reopen_later`]. It
    /// comes back only while the text is still a command line.
    pub fn take_reopen(&mut self) -> bool {
        let wanted = core::mem::take(&mut self.reopen);
        if wanted && self.mode() == Mode::Command {
            self.closed = false;
            return true;
        }
        false
    }

    /// A key reached the popup's window. The highlight moves there. A key that asks for more is left for the main window
    /// ([`Self::defer`]) and the popup is dismissed.
    ///
    /// The state keeps the popup open here. The engine closes the window as the user's own close and the main window hears `Dismissed`
    /// ([`Self::close_popup`] and the effect follow there). A state that closed the popup first would make the close the app's own, which
    /// raises no `Dismissed`: the popup would go and the command would never run.
    pub fn list_key(&mut self, key: Key, ctx: &Ctx<'_>) -> PopupKey {
        match self.press(key, ctx) {
            Effect::Pass | Effect::Nothing => PopupKey::Ignore,
            Effect::Redraw => PopupKey::Redraw,
            other => {
                self.defer(other);
                PopupKey::Dismiss
            }
        }
    }

    /// The room between the bar and the window's edge or the keyboard, as the window measured it last.
    #[must_use]
    pub fn room_px(&self) -> Option<f32> {
        self.room_px
    }

    /// The window measured the room the popup has.
    pub fn set_room_px(&mut self, room: f32) {
        self.room_px = (room.is_finite() && room > 0.0).then_some(room);
    }

    /// The lines run, for the file the app keeps.
    #[must_use]
    pub fn history(&self) -> &History {
        &self.history
    }

    /// Replaces the history (read from the file the app keeps).
    pub fn set_history(&mut self, history: History) {
        self.history = history;
    }

    /// How often each command ran, by name.
    #[must_use]
    pub fn used(&self) -> &BTreeMap<String, u32> {
        &self.used
    }

    /// Replaces the counts (read from the file the app keeps). At most `max_commands` names are kept.
    pub fn set_used(&mut self, mut used: BTreeMap<String, u32>) {
        while used.len() > self.limits.max_commands {
            let Some(first) = used.keys().next().cloned() else { break };
            used.remove(&first);
        }
        self.used = used;
    }

    /// Whether this cap is reported for the first time. The caller prints one line then.
    pub fn first_report(&mut self, cap: Capped) -> bool {
        let slot = &mut self.reported[cap as usize];
        let first = !*slot;
        *slot = true;
        first
    }

    /// The words of a report, in English, for the log.
    #[must_use]
    pub fn report_line(&self, cap: Capped) -> String {
        match cap {
            Capped::Line => format!("the line is cut at {} characters", self.limits.max_chars),
            Capped::Commands => format!("only the first {} commands are listed", self.limits.max_commands),
            Capped::Rows => format!("only the first {} rows are listed", self.limits.max_rows),
        }
    }

    /// The text of a bar made again from a saved state (a scene): kept as it is (cut at the line's cap), the popup of commands
    /// closed, nothing ranked. The window's own typing goes through [`BarState::set_text`].
    pub fn restore_text(&mut self, text: &str) {
        let (kept, _cut) = cap_chars(text, self.limits.max_chars);
        self.text = kept.to_string();
        self.hits.clear();
        self.highlight = 0;
        self.closed = true;
        self.message = None;
    }

    /// The field reported new text. Returns the text the field must show instead when the line was cut, and the caps that were hit.
    pub fn set_text(&mut self, text: &str, ctx: &Ctx<'_>) -> (Option<String>, Vec<Capped>) {
        let mut hit = Vec::new();
        let (kept, cut) = cap_chars(text, self.limits.max_chars);
        if cut {
            hit.push(Capped::Line);
        }
        let changed = self.text != kept;
        let replacement = cut.then(|| kept.to_string());
        self.text = kept.to_string();
        if changed {
            self.closed = false;
            self.results_closed = false;
            self.message = None;
            self.history.reset_walk();
        }
        if ctx.registry.capped() {
            hit.push(Capped::Commands);
        }
        self.refresh(ctx, &mut hit);
        (replacement, hit)
    }

    /// Ranks the commands again for the text. The highlight goes back to the first row.
    fn refresh(&mut self, ctx: &Ctx<'_>, hit: &mut Vec<Capped>) {
        self.highlight = 0;
        self.result_row = 0;
        self.navigated = false;
        if self.mode() == Mode::Command {
            let typed = self.typed().to_string();
            let max = self.limits.max_rows;
            let mut hits = filter(ctx, &typed, &self.used, max.saturating_add(1));
            if hits.len() > max {
                hits.truncate(max);
                hit.push(Capped::Rows);
            }
            self.hits = hits;
        } else {
            self.hits.clear();
        }
    }

    /// The text was emptied (a command ran, a search ended).
    pub fn reset(&mut self, ctx: &Ctx<'_>) {
        self.text.clear();
        self.closed = false;
        self.results_closed = false;
        self.message = None;
        self.history.reset_walk();
        let mut ignored = Vec::new();
        self.refresh(ctx, &mut ignored);
    }

    /// The popup closes (a press outside it) and the text stays.
    pub fn close_popup(&mut self) {
        self.closed = true;
        self.results_closed = true;
    }

    /// A row of the popup was highlighted by the pointer.
    pub fn highlight_row(&mut self, row: usize) {
        if row < self.hits.len() {
            self.highlight = row;
            self.navigated = true;
        }
    }

    /// A command ran: it counts, and the line goes to the history.
    pub fn ran(&mut self, ctx: &Ctx<'_>, index: usize, line: &str) {
        if let Some(command) = ctx.registry.get(index) {
            if !command.is_builtin() && (self.used.len() < self.limits.max_commands || self.used.contains_key(command.name)) {
                let count = self.used.entry(command.name.to_string()).or_insert(0);
                *count = count.saturating_add(1);
            }
        }
        self.history.push(line);
    }

    /// The line of a command as the history keeps it: `/name args`.
    #[must_use]
    pub fn line_of(command: &Command, args: &str) -> String {
        if args.is_empty() {
            format!("/{}", command.name)
        } else {
            format!("/{} {}", command.name, args)
        }
    }

    /// What the row at `row` runs: the number of the command and its arguments.
    #[must_use]
    pub fn run_of(&self, ctx: &Ctx<'_>, row: usize) -> Option<(usize, String)> {
        let hit = self.hits.get(row)?;
        let command = ctx.registry.get(hit.index)?;
        let args = match hit.choice {
            Some(choice) => match command.args {
                Args::Choice(choices) => choices.get(choice).map(|c| (*c).to_string())?,
                _ => String::new(),
            },
            None => after_name(self.typed(), command.name).filter(|_| command.args.takes_text()).unwrap_or("").to_string(),
        };
        Some((hit.index, args))
    }

    /// A key in the field. The answer says what to carry out.
    pub fn press(&mut self, key: Key, ctx: &Ctx<'_>) -> Effect {
        // a walk through the lines that ran goes on with up and down, whatever the line has become
        if self.history.walking() {
            match key {
                Key::Up => return self.walk(true, ctx),
                Key::Down => return self.walk(false, ctx),
                _ => {}
            }
        }
        match (self.mode(), key) {
            (Mode::Command, _) => self.press_in_commands(key, ctx),
            (Mode::Search, _) if self.results_open() => self.press_in_results(key, ctx),
            (Mode::Search, Key::Enter) => {
                if self.needle().is_empty() {
                    Effect::Nothing
                } else {
                    self.history.reset_walk();
                    Effect::Step { forward: true }
                }
            }
            (Mode::Search, Key::ShiftEnter) => {
                if self.needle().is_empty() {
                    Effect::Nothing
                } else {
                    Effect::Step { forward: false }
                }
            }
            (Mode::Search, Key::Escape) => {
                if self.text.is_empty() {
                    Effect::Blur
                } else {
                    self.reset(ctx);
                    Effect::Clear
                }
            }
            (Mode::Search, Key::Up) if self.text.is_empty() => self.walk(true, ctx),
            (Mode::Search, _) => Effect::Pass,
        }
    }

    /// Up and down through the lines that ran.
    fn walk(&mut self, up: bool, ctx: &Ctx<'_>) -> Effect {
        let line = if up { self.history.up(&self.text) } else { self.history.down() };
        match line {
            Some(line) => {
                self.put_text(line.clone(), ctx);
                Effect::Complete(line)
            }
            None => Effect::Nothing,
        }
    }

    /// Takes `text` as the text of the field and ranks again. The walk through the history goes on.
    fn put_text(&mut self, text: String, ctx: &Ctx<'_>) {
        self.text = text;
        self.closed = false;
        self.results_closed = false;
        self.message = None;
        let mut ignored = Vec::new();
        self.refresh(ctx, &mut ignored);
    }

    /// Keys while the text starts with a slash.
    fn press_in_commands(&mut self, key: Key, ctx: &Ctx<'_>) -> Effect {
        let open = self.popup_open();
        let last = self.hits.len().saturating_sub(1);
        match key {
            // Escape clears the line, which closes the popup with it: two presses leave the bar (this one, then the one in the empty bar)
            Key::Escape => {
                self.reset(ctx);
                Effect::Clear
            }
            Key::Up | Key::Down | Key::Home | Key::End | Key::PageUp | Key::PageDown if !open || self.hits.is_empty() => Effect::Pass,
            Key::Up => self.move_to(if self.highlight == 0 { last } else { self.highlight - 1 }),
            Key::Down => self.move_to(if self.highlight >= last { 0 } else { self.highlight + 1 }),
            Key::PageUp => self.move_to(self.highlight.saturating_sub(PAGE_ROWS)),
            Key::PageDown => self.move_to((self.highlight + PAGE_ROWS).min(last)),
            Key::Home => self.move_to(0),
            Key::End => self.move_to(last),
            Key::Tab => self.complete(ctx),
            Key::Enter | Key::ShiftEnter => self.enter(ctx),
        }
    }

    /// Keys while the results popover shows. The arrows move in it, Enter goes to the highlighted row (or opens the whole list when
    /// that row says so, or when nothing was found), Shift and Enter open the whole list, Escape ends the search like a console that
    /// is put away: the text goes and the next Escape gives the keyboard back to the page.
    fn press_in_results(&mut self, key: Key, ctx: &Ctx<'_>) -> Effect {
        let rows = self.result_rows();
        let last = rows.saturating_sub(1);
        match key {
            Key::Escape => {
                self.reset(ctx);
                Effect::Clear
            }
            Key::Up | Key::Down | Key::Home | Key::End | Key::PageUp | Key::PageDown | Key::Tab if rows == 0 => Effect::Pass,
            Key::Up => self.move_result(if self.result_row == 0 { last } else { self.result_row - 1 }),
            Key::Down => self.move_result(if self.result_row >= last { 0 } else { self.result_row + 1 }),
            Key::PageUp => self.move_result(self.result_row.saturating_sub(PAGE_ROWS)),
            Key::PageDown => self.move_result((self.result_row + PAGE_ROWS).min(last)),
            Key::Home => self.move_result(0),
            Key::End => self.move_result(last),
            Key::Tab => Effect::Pass,
            Key::ShiftEnter => Effect::ShowAll,
            Key::Enter => {
                if self.result_row < self.results_listed {
                    self.history.reset_walk();
                    Effect::OpenResult { row: self.result_row }
                } else {
                    Effect::ShowAll
                }
            }
        }
    }

    /// The highlight of the results popover moves to a row.
    fn move_result(&mut self, row: usize) -> Effect {
        self.result_row = row;
        Effect::Redraw
    }

    /// The highlight moves to a row. The pointer or the arrows chose it, so Enter runs it.
    fn move_to(&mut self, row: usize) -> Effect {
        self.highlight = row;
        self.navigated = true;
        Effect::Redraw
    }

    /// Tab: the name of the highlighted command, and a space.
    fn complete(&mut self, ctx: &Ctx<'_>) -> Effect {
        let Some(hit) = self.hits.get(self.highlight).copied() else {
            return Effect::Nothing;
        };
        let Some(command) = ctx.registry.get(hit.index) else {
            return Effect::Nothing;
        };
        let text = match (hit.choice, command.args) {
            (Some(i), Args::Choice(choices)) => format!("/{} {}", command.name, choices.get(i).copied().unwrap_or("")),
            _ => format!("/{} ", command.name),
        };
        self.put_text(text.clone(), ctx);
        Effect::Complete(text)
    }

    /// Enter: the highlighted command runs. A bare slash runs nothing until a row is chosen.
    fn enter(&mut self, ctx: &Ctx<'_>) -> Effect {
        if self.typed().trim().is_empty() && !self.navigated {
            return Effect::Nothing;
        }
        let Some((index, args)) = self.run_of(ctx, self.highlight) else {
            return Effect::Nothing;
        };
        let Some(command) = ctx.registry.get(index) else {
            return Effect::Nothing;
        };
        if let Some(reason) = ctx.reason(index) {
            self.message = Some(reason.to_string());
            self.closed = false;
            return Effect::Redraw;
        }
        if let Args::Required(hint) = command.args {
            if args.is_empty() {
                let text = format!("/{} ", command.name);
                self.put_text(text.clone(), ctx);
                self.message = Some(hint.to_string());
                return Effect::Complete(text);
            }
        }
        Effect::Run { index, args }
    }
}

#[cfg(test)]
#[path = "command_bar_rules_test.rs"]
mod command_bar_rules_test;

#[cfg(test)]
#[path = "command_bar_escape_test.rs"]
mod command_bar_escape_test;

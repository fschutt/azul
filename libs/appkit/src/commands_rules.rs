//! What can be done with one thing (a row, a card, a page), as one list: plain data, no window. [`crate::commands`] draws it.
//!
//! An app says for each thing what it is called and which commands it has. One of them can be the main one: it stands there as a
//! button. All others are behind the "..." at the end of the row, and the whole list is the row's context menu, a phone's sheet
//! from below and the keyboard's menu. So no place has a row of text buttons, and a command cannot be in one menu and missing
//! in the other.
//!
//! - A command that cannot be chosen now is held ([`Command::held_while`]): it stays in the menu, grey, with its reason. It is left out
//!   only where it makes no sense for this kind of thing.
//! - A menu with one entry is a button: what would be alone behind the "..." stands beside the main button. Only what takes something
//!   away stays behind it even then.
//!
//! ```ignore
//! Commands::of("workspace-server-s1", "Mail server")
//!     .main(Command::new("server-update", "app-update", "download", Act::Update(id)).held_while(busy, "app-busy"))
//!     .with(Command::new("server-change", "app-change", "edit", Act::Change(id)))
//!     .danger(Command::new("server-remove", "app-remove", "delete", Act::Ask(Remove(id))))
//! ```

/// Whether a command can be chosen now. What cannot be chosen stays in the list and says why.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[must_use]
pub enum Held {
    /// It can be chosen.
    #[default]
    No,
    /// It cannot, for this reason (a key of the resources, or words as they are).
    Because(String),
}

/// What a command is among the others of its thing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weight {
    /// The one thing that is done here most: a button of its own.
    Main,
    /// What everybody knows by its sign (look again, copy): an icon beside the main button.
    Sign,
    /// In the menu.
    Usual,
    /// It takes something away: last in the menu, behind a line, red where the menu has colours. The app asks before it does it.
    Danger,
}

/// Whether a command is one of a few of which one is chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mark {
    /// It is no choice.
    #[default]
    None,
    /// It is the one that is chosen now.
    Chosen,
    /// It is another one of them.
    Open,
}

impl Mark {
    /// The mark of one of a few.
    #[must_use]
    pub const fn of(is_chosen: bool) -> Self {
        if is_chosen {
            Self::Chosen
        } else {
            Self::Open
        }
    }
}

/// One command of a thing.
#[derive(Clone, Debug, PartialEq)]
pub struct Command<A> {
    /// Its name for scenes and tests, and the id of its button if it is drawn as one.
    pub id: String,
    /// What the button and the menu say: a key of the resources, or words as they are.
    pub label: String,
    /// The name of a Material icon (a phone's sheet shows it).
    pub icon: &'static str,
    /// What the app does.
    pub act: A,
    /// Whether it can be chosen now.
    pub held: Held,
    /// Whether it is one of a few, and the one that is chosen.
    pub mark: Mark,
}

impl<A> Command<A> {
    /// A command that can be chosen.
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>, icon: &'static str, act: A) -> Self {
        Self { id: id.into(), label: label.into(), icon, act, held: Held::No, mark: Mark::None }
    }

    /// The command, held for `reason` while `holds`. A reason that is there already stays: the first one is the one to mend.
    #[must_use]
    pub fn held_while(mut self, holds: bool, reason: &str) -> Self {
        if holds && self.held == Held::No {
            self.held = Held::Because(reason.to_string());
        }
        self
    }

    /// The command as one of a few: the chosen one has a check mark.
    #[must_use]
    pub fn marked(mut self, is_chosen: bool) -> Self {
        self.mark = Mark::of(is_chosen);
        self
    }
}

/// A choice inside a menu: its name, and the few of which one is chosen. A menu shows it as a menu of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Group<A> {
    /// What is chosen: a key of the resources, or words as they are.
    pub label: String,
    /// The few.
    pub commands: Vec<Command<A>>,
}

/// One line of a menu.
#[derive(Debug, PartialEq)]
pub enum Row<'a, A> {
    /// A command.
    Command(Weight, &'a Command<A>),
    /// A choice in a menu of its own.
    Group(&'a Group<A>),
    /// A line between two parts.
    Line,
}

/// The commands of one thing.
#[derive(Clone, Debug, PartialEq)]
#[must_use]
pub struct Commands<A> {
    id: String,
    about: String,
    main: Option<Command<A>>,
    signs: Vec<Command<A>>,
    usual: Vec<Command<A>>,
    /// Before which of the usual ones there is a line.
    lines: Vec<usize>,
    groups: Vec<Group<A>>,
    danger: Vec<Command<A>>,
}

impl<A> Commands<A> {
    /// The list of the thing `about` (its name, the title of the sheet). `id` is the id of the thing in the window: the list has
    /// `ID-commands` and its "..." `ID-more`.
    pub fn of(id: impl Into<String>, about: impl Into<String>) -> Self {
        Self { id: id.into(), about: about.into(), main: None, signs: Vec::new(), usual: Vec::new(), lines: Vec::new(), groups: Vec::new(), danger: Vec::new() }
    }

    /// The main command. There is one: a second one takes its place, and the first goes into the menu.
    pub fn main(mut self, command: Command<A>) -> Self {
        if let Some(before) = self.main.replace(command) {
            self.usual.insert(0, before);
        }
        self
    }

    /// One more command that is an icon beside the main button.
    pub fn sign(mut self, command: Command<A>) -> Self {
        self.signs.push(command);
        self
    }

    /// One more command, in the menu.
    pub fn with(mut self, command: Command<A>) -> Self {
        self.usual.push(command);
        self
    }

    /// One more command, if it makes sense for this kind of thing. What only cannot be done now is [`Command::held_while`].
    pub fn with_some(self, command: Option<Command<A>>) -> Self {
        match command {
            Some(command) => self.with(command),
            None => self,
        }
    }

    /// A line in the menu: what comes next is another matter.
    pub fn line(mut self) -> Self {
        self.lines.push(self.usual.len());
        self
    }

    /// A choice in the menu, behind the other commands: `label` opens the few.
    pub fn group(mut self, label: impl Into<String>, commands: Vec<Command<A>>) -> Self {
        self.groups.push(Group { label: label.into(), commands });
        self
    }

    /// One more command that takes something away. The act opens a question, it does not do it.
    pub fn danger(mut self, command: Command<A>) -> Self {
        self.danger.push(command);
        self
    }

    /// [`Self::danger`], if it makes sense for this kind of thing.
    pub fn danger_some(self, command: Option<Command<A>>) -> Self {
        match command {
            Some(command) => self.danger(command),
            None => self,
        }
    }

    /// The id of the thing.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The id of the box that holds the main button and the "...".
    #[must_use]
    pub fn box_id(&self) -> String {
        format!("{}-commands", self.id)
    }

    /// The id of the "...".
    #[must_use]
    pub fn more_id(&self) -> String {
        format!("{}-more", self.id)
    }

    /// The name of the thing.
    #[must_use]
    pub fn about(&self) -> &str {
        &self.about
    }

    /// The main command.
    #[must_use]
    pub const fn main_command(&self) -> Option<&Command<A>> {
        self.main.as_ref()
    }

    /// Every command, the main one first, what takes something away last.
    pub fn all(&self) -> impl Iterator<Item = (Weight, &Command<A>)> {
        let main = self.main.iter().map(|command| (Weight::Main, command));
        let signs = self.signs.iter().map(|command| (Weight::Sign, command));
        let usual = self.usual.iter().map(|command| (Weight::Usual, command));
        let groups = self.groups.iter().flat_map(|group| &group.commands).map(|command| (Weight::Usual, command));
        main.chain(signs).chain(usual).chain(groups).chain(self.danger.iter().map(|command| (Weight::Danger, command)))
    }

    /// Is there nothing to do?
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.all().next().is_none()
    }

    /// The command called `id`.
    #[must_use]
    pub fn find(&self, id: &str) -> Option<&Command<A>> {
        self.all().map(|(_, command)| command).find(|command| command.id == id)
    }

    /// The commands that stand there as buttons: the main one, and what would be alone behind the "...". What takes something away is
    /// never one.
    #[must_use]
    pub fn buttons(&self) -> Vec<&Command<A>> {
        let is_alone = self.usual.len() == 1 && self.groups.is_empty() && self.danger.is_empty();
        self.main.iter().chain(self.usual.iter().filter(|_| is_alone)).collect()
    }

    /// Is there one command, and may it stand there by itself?
    #[must_use]
    pub fn is_one_button(&self) -> bool {
        self.all().count() == 1 && self.groups.is_empty() && self.danger.is_empty()
    }

    /// The commands that are an icon beside it.
    #[must_use]
    pub fn signs(&self) -> &[Command<A>] {
        &self.signs
    }

    /// The menu behind the "...": everything that is not beside it already. Empty: there is no "...".
    #[must_use]
    pub fn behind_the_dots(&self) -> Vec<Row<'_, A>> {
        let buttons: Vec<&str> = self.buttons().iter().map(|command| command.id.as_str()).collect();
        self.menu(|weight, command| weight != Weight::Sign && !buttons.contains(&command.id.as_str()))
    }

    /// The menu of the thing itself (the context menu): every command.
    #[must_use]
    pub fn whole_menu(&self) -> Vec<Row<'_, A>> {
        self.menu(|_, _| true)
    }

    /// The commands that `is_in` lets in, with the lines between the parts. No menu begins or ends with a line, and none has two in a row.
    fn menu(&self, is_in: impl Fn(Weight, &Command<A>) -> bool) -> Vec<Row<'_, A>> {
        const GROUPS: usize = usize::MAX - 1;
        const DANGER: usize = usize::MAX;
        let head = self.main.iter().map(|command| (0, Weight::Main, command)).chain(self.signs.iter().map(|command| (0, Weight::Sign, command)));
        let usual = self.usual.iter().enumerate().map(|(at, command)| (self.lines.iter().filter(|line| **line <= at).count(), Weight::Usual, command));
        let danger = self.danger.iter().map(|command| (DANGER, Weight::Danger, command));
        let mut entries: Vec<(usize, Row<'_, A>)> = head.chain(usual).chain(danger).filter(|(_, weight, command)| is_in(*weight, command)).map(|(part, weight, command)| (part, Row::Command(weight, command))).collect();
        entries.extend(self.groups.iter().map(|group| (GROUPS, Row::Group(group))));
        entries.sort_by_key(|(part, _)| *part);
        let mut rows = Vec::new();
        let mut before = None;
        for (part, row) in entries {
            if before.is_some_and(|before| before != part) {
                rows.push(Row::Line);
            }
            before = Some(part);
            rows.push(row);
        }
        rows
    }
}

// ---- one of a few ----

/// How a choice of one out of several is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picker {
    /// The joined buttons of a segmented control: few and short.
    Segments,
    /// A list that opens.
    List,
}

/// The most segments of one control.
pub const MOST_SEGMENTS: usize = 6;
/// The most letters of all segments together, in a window and on a phone. A segment has about 24 px round its words.
pub const SEGMENT_LETTERS: usize = 60;
/// [`SEGMENT_LETTERS`] of a phone.
pub const SEGMENT_LETTERS_PHONE: usize = 22;

/// How the choice among `words` is drawn. A choice where nothing is chosen yet is a list: a segmented control always has one.
#[must_use]
pub fn picker_for<S: AsRef<str>>(words: &[S], chosen: Option<usize>, phone: bool) -> Picker {
    let letters: usize = words.iter().map(|word| word.as_ref().chars().count()).sum();
    let room = if phone { SEGMENT_LETTERS_PHONE } else { SEGMENT_LETTERS };
    let is_chosen = chosen.is_some_and(|at| at < words.len());
    if is_chosen && words.len() <= MOST_SEGMENTS && letters <= room {
        Picker::Segments
    } else {
        Picker::List
    }
}

#[cfg(test)]
#[path = "commands_rules_test.rs"]
mod commands_rules_test;

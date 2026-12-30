//! The half of the app: how a program gets onto a machine, and how an order goes there and its answer comes back.
//!
//! The crate opens no connection. The app brings one ([`Way`]), for example through the `ssh` of the computer.

use std::{
    fs::File,
    io::{self, Read as _, Seek as _, Write},
};

use azul_crypto::{rng::Rng, sig::SigningKeys};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    claim::{Claim, ClaimEnded},
    copied_path, frame, home_path, program_path, read_answer, seal, Act, Digest, Ended, Keys, Line, NoAnswer, NotSealed, Number, OrderSet, PublicKey, Refusal, ServerId, Shown,
    Unsure,
};

/// How the app signs in on the machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Login {
    Root,
    /// As another user, who may become root with `sudo` without a password.
    Sudo,
}

impl Login {
    #[must_use]
    pub fn of(user: &str) -> Login {
        if user == "root" { Login::Root } else { Login::Sudo }
    }
}

/// What the app starts on a machine. These are all commands there are, and none holds a value: SSH hands a command to a shell, and what a person typed
/// goes to the standard input of a program instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command {
    name: &'static str,
    login: Login,
    door: Door,
}

/// What a [`Command`] is for. A connection that is no shell, for example one between two programs of ours, looks here and needs no words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Door {
    /// Say which system and which processor the machine has.
    Machine,
    /// Take the file of the program.
    Place,
    /// Start that file, so that the machine gets its owner.
    Claim,
    /// Carry out one order.
    Order,
    /// Say whether the program is there.
    IsThere,
    /// Put a public key into the file of the SSH keys of an account. For a machine that has no program for orders yet.
    LetKeyIn(Account),
    /// Take a public key out of that file, for the account that signs in.
    TakeKeyOut,
    /// Run this text of the app in `sh`, for a machine or an account that has no program for orders. The text is a constant.
    Fixed(&'static str),
}

/// Whose file of SSH keys it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Account {
    /// Of the account that signs in.
    Own,
    /// Of this one. Root signs in, and the account itself writes its file: in its folder a link could lead root anywhere.
    Other(&'static str),
}

/// The work of [`Door::LetKeyIn`]. The standard input has three lines: the line for the file, the key in it, and the type and the key that signed in. The
/// third one is empty when somebody signed in with a password, or when the file is of another account.
///
/// The options that stand before the key that signed in (`from="192.0.2.1"`, `restrict`) are put before the new line too. So a new key may never do more
/// than the one it comes after.
///
/// It prints `added`, or `there` when a line has the key already. A last line without an end gets one first, or the new key would become a part of it.
/// There is no `'` and no `!` in it, because it stands between two `'` in the words for a shell that can be any.
static LET_KEY_IN: &str = r#"set -eu; umask 077; IFS= read -r line; IFS= read -r key; IFS= read -r like || like=; test -n "$key"; front=; seen=no; file="$HOME/.ssh/authorized_keys"; mkdir -p "$HOME/.ssh"; touch "$file"; while read -r one || test -n "$one"; do case "$one" in *"$key"*) echo there; exit 0;; esac; if test -n "$like" && test "$seen" = no; then case "$one" in [#]*) ;; *"${like#* }"*) front=${one%%"${like#* }"*}; front=${front%"${like%% *}"*}; seen=yes;; esac; fi; done < "$file"; if test -s "$file" && test -n "$(tail -c 1 "$file")"; then echo >> "$file"; fi; printf "%s%s\n" "$front" "$line" >> "$file"; echo added"#;

/// The work of [`Door::TakeKeyOut`]. The standard input has two lines: the key that goes, and the one that has to stay there.
///
/// It prints `removed`. It changes nothing and ends with 3 when the key that stays is not there, with 4 when one line has both keys, and with 5 when the
/// new file could not be written whole.
static TAKE_KEY_OUT: &str = r#"set -eu; umask 077; IFS= read -r old; IFS= read -r keep; test -n "$old"; test -n "$keep"; file="$HOME/.ssh/authorized_keys"; kept=no; while IFS= read -r one || test -n "$one"; do case "$one" in *"$old"*"$keep"* | *"$keep"*"$old"*) exit 4;; *"$keep"*) kept=yes;; esac; done < "$file"; test "$kept" = yes || exit 3; new="$file.azlin-$$"; trap "rm -f \"\$new\"" 0; while IFS= read -r one || test -n "$one"; do case "$one" in *"$old"*) ;; *) printf "%s\n" "$one" || exit 5;; esac; done < "$file" > "$new" || exit 5; if test -L "$file"; then cat "$new" > "$file"; else mv -f "$new" "$file"; fi; echo removed"#;

/// Whether `text` can stand between two `'` for a shell that can be any. `'` ends the words, `!` is a command of its own for some shells, and some take
/// no line break there.
const fn is_one_word(text: &str) -> bool {
    let (letters, mut at) = (text.as_bytes(), 0);
    while at < letters.len() {
        if matches!(letters[at], b'\'' | b'!' | b'\n' | 0) {
            return false;
        }
        at += 1;
    }
    at > 0
}

const _: () = assert!(is_one_word(LET_KEY_IN) && is_one_word(TAKE_KEY_OUT));

/// Whether `name` has letters, digits and `-` only, and at least one of them: `azlin-root` has, `a b` and `a;b` have not.
const fn is_plain_name(name: &str) -> bool {
    let (letters, mut at) = (name.as_bytes(), 0);
    while at < letters.len() {
        if !(letters[at].is_ascii_alphanumeric() || letters[at] == b'-') {
            return false;
        }
        at += 1;
    }
    at > 0
}

impl Command {
    /// The name of a program stands in the words for the shell of a machine ([`Command::text`]), so a name with a space or a quote does not compile.
    fn of<S: OrderSet>(login: Login, door: Door) -> Command {
        const { assert!(is_plain_name(S::NAME), "the name of a program has letters, digits and `-` only") };
        Command { name: S::NAME, login, door }
    }

    /// Asks which system and which processor the machine has, before a program for it is chosen.
    #[must_use]
    pub fn machine<S: OrderSet>() -> Command {
        Command::of::<S>(Login::Root, Door::Machine)
    }

    /// Writes the file of the program from the standard input into a folder that only root can open.
    ///
    /// It is a new file each time: `set -C` lets the shell write only where nothing is, so two copies at once never mix.
    #[must_use]
    pub fn place<S: OrderSet>(login: Login) -> Command {
        Command::of::<S>(login, Door::Place)
    }

    /// Starts that file, which takes the owner of the machine. The file compares itself with the digest in the claim while it runs, so there is no
    /// moment between the look and the start in which it could become another one.
    #[must_use]
    pub fn claim<S: OrderSet>(login: Login) -> Command {
        Command::of::<S>(login, Door::Claim)
    }

    /// Starts the program for one order. A key that may do only this has the same command in `authorized_keys` ([`Command::text`]).
    #[must_use]
    pub fn order<S: OrderSet>(login: Login) -> Command {
        Command::of::<S>(login, Door::Order)
    }

    /// Asks whether the program is there and can be started. Everybody may look into its folder, so this needs no `sudo`.
    #[must_use]
    pub fn is_there<S: OrderSet>() -> Command {
        Command::of::<S>(Login::Root, Door::IsThere)
    }

    /// Puts a public key into the file of the SSH keys of `account`.
    ///
    /// The name of an account with a space or a quote does not compile in a constant.
    #[must_use]
    pub const fn let_key_in(account: Account) -> Command {
        match account {
            Account::Own => {}
            Account::Other(name) => assert!(is_plain_name(name), "the name of an account of ours has letters, digits and `-` only"),
        }
        Command { name: "", login: Login::Root, door: Door::LetKeyIn(account) }
    }

    /// Takes a public key out of the file of the SSH keys of the account that signs in, and only while another one stays there.
    #[must_use]
    pub const fn take_key_out() -> Command {
        Command { name: "", login: Login::Root, door: Door::TakeKeyOut }
    }

    /// Runs `text` in `sh` in the account that signs in. What it works on comes on its standard input, for example one value in each line that
    /// `IFS= read -r name` takes, and never stands in the text:
    ///
    /// ```
    /// use azlin_orders::send::Command;
    /// static FREE: Command = Command::fixed("IFS= read -r folder; df -Pk -- \"$folder\"");
    /// ```
    ///
    /// Give it to a `static`: a text that has a `'`, a `!` or a line break then does not compile. `concat!` makes one line of many.
    ///
    /// # Panics
    ///
    /// The text has one of these and is no constant.
    #[must_use]
    pub const fn fixed(text: &'static str) -> Command {
        assert!(is_one_word(text), "the text stands between two quotes: it has no single quote, no exclamation mark and no line break");
        Command { name: "", login: Login::Root, door: Door::Fixed(text) }
    }

    /// What it is for.
    #[must_use]
    pub fn door(&self) -> Door {
        self.door
    }

    /// The words for the shell of the machine.
    #[must_use]
    pub fn text(&self) -> String {
        let (program, copied) = (program_path(self.name), copied_path(self.name));
        let sudo = match self.login {
            Login::Root => "",
            Login::Sudo => "sudo -n ",
        };
        match self.door {
            Door::Machine => "uname -sm".to_string(),
            Door::Place => {
                let home = home_path(self.name);
                format!("{sudo}sh -c 'umask 077 && mkdir -p {home} && rm -f {copied} && set -C && cat > {copied} && chmod 700 {copied}'")
            }
            Door::Claim => format!("{sudo}{copied} claim"),
            Door::Order => format!("{sudo}{program} order"),
            Door::IsThere => format!("test -x {program} && echo there || echo missing"),
            Door::LetKeyIn(Account::Own) => format!("sh -c '{LET_KEY_IN}'"),
            Door::LetKeyIn(Account::Other(name)) => format!("runuser -u {name} -- env HOME=\"$(getent passwd {name} | cut -d: -f6)\" sh -c '{LET_KEY_IN}'"),
            Door::TakeKeyOut => format!("sh -c '{TAKE_KEY_OUT}'"),
            Door::Fixed(text) => format!("sh -c '{text}'"),
        }
    }
}

/// How a command on a machine ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reached<E> {
    /// It ran to its end with this exit code, and printed this.
    Ran { code: i32, printed: Vec<u8> },
    /// It was not started: there was no connection, or the machine did not let us in.
    NotStarted(E),
    /// The connection ended before the command did, or its time was over. What it did is not known.
    Broke(E),
}

/// What goes to the standard input of a command: an order or a claim, and what follows it.
#[derive(Debug)]
pub struct Input<'a> {
    pub first: Zeroizing<Vec<u8>>,
    pub file: Behind<'a>,
}

/// The file behind an order.
#[derive(Clone, Copy, Debug)]
pub enum Behind<'a> {
    Nothing,
    Bytes(&'a [u8]),
    /// An open file, from its start to its end. For one that is too large for the memory, for example an image of a disk.
    File(&'a File),
}

impl Input<'_> {
    /// An order or a claim that nothing follows.
    #[must_use]
    pub fn of(first: Zeroizing<Vec<u8>>) -> Input<'static> {
        Input { first, file: Behind::Nothing }
    }

    /// Writes all of it. A file goes in small pieces.
    ///
    /// # Errors
    ///
    /// The file cannot be read, or the connection does not take it.
    pub fn write_to(&self, to: &mut dyn Write) -> io::Result<()> {
        to.write_all(&self.first)?;
        match self.file {
            Behind::Nothing => {}
            Behind::Bytes(bytes) => to.write_all(bytes)?,
            Behind::File(mut file) => {
                // the order can go twice, and the file then too
                file.rewind()?;
                let mut piece = vec![0; 1 << 16];
                loop {
                    match file.read(&mut piece) {
                        Ok(0) => break,
                        Ok(read) => to.write_all(&piece[..read])?,
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                        Err(error) => return Err(error),
                    }
                }
            }
        }
        to.flush()
    }

    /// All of it in memory, for a connection that takes nothing else.
    ///
    /// # Errors
    ///
    /// The file cannot be read.
    pub fn whole(self) -> io::Result<Zeroizing<Vec<u8>>> {
        match self.file {
            Behind::Nothing => Ok(self.first),
            Behind::Bytes(bytes) => {
                // the first bytes can hold a password, so they do not stay behind in a buffer that grew
                let mut all = Zeroizing::new(Vec::with_capacity(self.first.len() + bytes.len()));
                self.write_to(&mut *all).map(|()| all)
            }
            Behind::File(file) => {
                let length = usize::try_from(file.metadata()?.len()).map_err(|_| io::ErrorKind::OutOfMemory)?;
                let mut all = Zeroizing::new(Vec::with_capacity(self.first.len().saturating_add(length)));
                self.write_to(&mut *all).map(|()| all)
            }
        }
    }
}

/// A connection to a machine.
pub trait Way {
    /// Why there was none, in the words of the app.
    type Error;

    /// Starts `command`, writes `input` to its standard input, and closes that.
    fn start(&self, command: Command, input: Input<'_>) -> Reached<Self::Error>;
}

/// What the app keeps about a machine that takes its orders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Known {
    pub server: ServerId,
    /// The highest number that this computer has used. Another computer can be further.
    pub last: Number,
    /// The number of the last order that changed something, as the machine said it at the last look. When it says a lower one later, its disk was set back
    /// to an older copy.
    #[serde(default = "before_the_first")]
    pub changed: Number,
}

const fn before_the_first() -> Number {
    Number::NONE
}

/// What came of sending an order.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sent<D, N, E> {
    /// The answer of the program. An answer that did not come is [`Ended::NotKnown`].
    Ended(Ended<D, N>),
    /// Nothing was sent.
    NotStarted(E),
    NotSealed(NotSealed),
    /// The program is not on the machine, so nothing was done.
    NoProgram,
    /// The machine says that the highest number of all is used. Only a machine that lies says that.
    NoNumber,
}

/// A machine that a program can be made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Processor {
    X86_64,
    Aarch64,
}

/// What a machine is.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MachineIs<E> {
    Linux(Processor),
    /// Another system or another processor.
    Other,
    NotStarted(E),
    /// It gave no answer.
    NotKnown,
}

/// Asks the machine what it is.
pub fn machine<S: OrderSet, W: Way>(way: &W) -> MachineIs<W::Error> {
    let printed = match way.start(Command::machine::<S>(), Input::of(Zeroizing::new(Vec::new()))) {
        Reached::Ran { code: 0, printed } => printed,
        Reached::Ran { .. } | Reached::Broke(_) => return MachineIs::NotKnown,
        Reached::NotStarted(why) => return MachineIs::NotStarted(why),
    };
    match last_line(&printed).as_deref() {
        Some("Linux x86_64") => MachineIs::Linux(Processor::X86_64),
        Some("Linux aarch64") => MachineIs::Linux(Processor::Aarch64),
        Some(_) => MachineIs::Other,
        None => MachineIs::NotKnown,
    }
}

/// The answer of a command: a `.bashrc` can print a greeting before it.
fn last_line(printed: &[u8]) -> Option<String> {
    String::from_utf8_lossy(printed).lines().map(str::trim).rfind(|line| !line.is_empty()).map(str::to_string)
}

/// Whether the program is on a machine.
enum There {
    Yes,
    No,
    NotKnown,
}

fn there<S: OrderSet, W: Way>(way: &W) -> There {
    match way.start(Command::is_there::<S>(), Input::of(Zeroizing::new(Vec::new()))) {
        Reached::Ran { code: 0, printed } => match last_line(&printed).as_deref() {
            Some("there") => There::Yes,
            Some("missing") => There::No,
            Some(_) | None => There::NotKnown,
        },
        Reached::Ran { .. } | Reached::NotStarted(_) | Reached::Broke(_) => There::NotKnown,
    }
}

/// What came of bringing a program to a new machine.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Brought<E> {
    /// What the program said to the claim. After [`crate::Claimed`] the app keeps [`Known`].
    Claim(ClaimEnded),
    /// Nothing was copied.
    NotStarted(E),
    /// The file did not arrive, for example because the disk is full or `sudo` asks for a password. The program was not started.
    NotCopied { code: i32 },
    /// The connection broke while the file was copied, or before it was started. It can be done again.
    Broke(E),
    /// The claim is longer than it may be, which no key of today is.
    TooLong,
}

/// Copies `program` to a new machine and makes the computer with this `key` its owner. It can be done again after any failure: a machine that has the
/// key in its list says so.
pub fn bring<S: OrderSet, W: Way>(way: &W, login: Login, program: &[u8], name: Shown, key: PublicKey) -> Brought<W::Error> {
    let Some(claim) = (Claim { program: Digest::of(program), name, key }).to_bytes() else { return Brought::TooLong };
    match way.start(Command::place::<S>(login), Input { first: Zeroizing::new(Vec::new()), file: Behind::Bytes(program) }) {
        Reached::Ran { code: 0, .. } => {}
        Reached::Ran { code, .. } => return Brought::NotCopied { code },
        Reached::NotStarted(why) => return Brought::NotStarted(why),
        Reached::Broke(why) => return Brought::Broke(why),
    }
    match way.start(Command::claim::<S>(login), Input::of(claim)) {
        Reached::Ran { printed, .. } => Brought::Claim(read_answer(&printed).unwrap_or_else(|not| Ended::NotKnown(Unsure::from(not)))),
        Reached::NotStarted(why) | Reached::Broke(why) => Brought::Broke(why),
    }
}

/// The computer of an owner or an admin.
pub struct Sender<'a, W> {
    pub way: &'a W,
    pub login: Login,
    pub keys: &'a SigningKeys,
    /// How this computer is called in the list of a machine that it sets up, for example `Anna, laptop`.
    pub name: &'a str,
}

impl<W: Way> Sender<'_, W> {
    /// Sends an order of the program's own list. `file` follows it when the order names one.
    ///
    /// `known` counts on before anything is sent, so the caller stores it whatever the answer is.
    pub fn own<S: OrderSet>(&self, known: &mut Known, order: S, file: &[u8], rng: &mut dyn Rng) -> Sent<S::Done, S::No, W::Error> {
        self.send::<S, _, _>(known, &Act::Own(order), Behind::Bytes(file), rng)
    }

    /// The same with a file that is too large for the memory. It is read while it is sent.
    pub fn own_with<S: OrderSet>(&self, known: &mut Known, order: S, file: &File, rng: &mut dyn Rng) -> Sent<S::Done, S::No, W::Error> {
        self.send::<S, _, _>(known, &Act::Own(order), Behind::File(file), rng)
    }

    /// Sends an order that every program understands to the program with the list `S`.
    pub fn frame<S: OrderSet>(&self, known: &mut Known, order: frame::Order, file: &[u8], rng: &mut dyn Rng) -> Sent<frame::Done, frame::No, W::Error> {
        self.send::<S, _, _>(known, &Act::Frame(order), Behind::Bytes(file), rng)
    }

    /// Gives the machine another list of keys. `was` is the list that the person saw and that `lines` began as. When it is another one by now, the
    /// machine changes nothing and says so ([`frame::No::ListChanged`]).
    pub fn set_keys<S: OrderSet>(&self, known: &mut Known, was: &Keys, lines: Vec<Line>, rng: &mut dyn Rng) -> Sent<frame::Done, frame::No, W::Error> {
        self.frame::<S>(known, frame::Order::SetKeys { was: was.digest(), keys: lines }, &[], rng)
    }

    fn send<S: OrderSet, D: DeserializeOwned, N: DeserializeOwned>(&self, known: &mut Known, act: &Act<S>, file: Behind<'_>, rng: &mut dyn Rng) -> Sent<D, N, W::Error> {
        // an order that was refused for its number was not carried out, and goes once more with the next one
        let last = match self.once(known, act, file, rng) {
            // another computer has given orders since
            Sent::Ended(Ended::Refused(Refusal::Used { last })) if last >= known.last => last,
            // This one counts on from a number that another server named in the place of this one, or the disk was set back to a copy that is years old. In
            // the second case somebody may have kept the orders since then, and each number in between would fit again. So this goes as far as the machine
            // lets it, and not to the next number.
            Sent::Ended(Ended::Refused(Refusal::TooFar { last })) if last < known.last => last.furthest(),
            other => return other,
        };
        match last.next() {
            Some(_) => {
                known.last = last;
                self.once(known, act, file, rng)
            }
            None => Sent::NoNumber,
        }
    }

    fn once<S: OrderSet, D: DeserializeOwned, N: DeserializeOwned>(&self, known: &mut Known, act: &Act<S>, file: Behind<'_>, rng: &mut dyn Rng) -> Sent<D, N, W::Error> {
        let Some(number) = known.last.next() else { return Sent::NoNumber };
        let sealed = match seal(self.keys, known.server, number, act, rng) {
            Ok(sealed) => sealed,
            Err(why) => return Sent::NotSealed(why),
        };
        known.last = number;
        match self.way.start(Command::order::<S>(self.login), Input { first: sealed, file }) {
            Reached::Ran { code, printed } => match (read_answer(&printed), code) {
                (Ok(ended), _) => Sent::Ended(ended),
                // what a shell ends with when there is no such program, or none that starts here
                (Err(NoAnswer::None), 126 | 127) => Sent::NoProgram,
                (Err(not), 0) => Sent::Ended(Ended::NotKnown(Unsure::from(not))),
                // `sudo` ends with 1 when there is no such program, and with 1 when it wants a password. So the machine is asked
                (Err(not @ NoAnswer::None), _) => match there::<S, W>(self.way) {
                    There::No => Sent::NoProgram,
                    There::Yes | There::NotKnown => Sent::Ended(Ended::NotKnown(Unsure::from(not))),
                },
                (Err(not), _) => Sent::Ended(Ended::NotKnown(Unsure::from(not))),
            },
            Reached::NotStarted(why) => Sent::NotStarted(why),
            Reached::Broke(_) => Sent::Ended(Ended::NotKnown(Unsure::NoAnswer)),
        }
    }
}

#[cfg(all(test, unix))]
#[path = "send_test.rs"]
mod send_test;

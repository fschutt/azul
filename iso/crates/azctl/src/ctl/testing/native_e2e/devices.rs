//! One device signs in and syncs a folder on a real node: the shortest way through everything.
//!
//! The devices are the program `azdrive`, each with folders of its own ([`computers`](super::computers)). The
//! test gives the first one the line of the storage and nothing else, no key and no credential:
//!
//! | step | what has to come of it |
//! |---|---|
//! | the laptop makes an account from the line of the storage | it is signed in, and a recovery code is in a file |
//! | the laptop syncs a folder | the bytes went to the node over `azlin/1` |
//! | the phone shows its code, the laptop lets it in, and it syncs | it has the folder, byte for byte |
//! | the phone writes, changes and deletes | the laptop has the same |
//! | a stranger, whom nobody has let in, comes with the answer that was for the phone | a node refuses it |
//! | the laptop takes out every other device, then writes a new file | |
//! | the phone asks, reads, syncs and tries to come in again | refused each time, and its folder stays as it was |
//! | a tablet is let in | it has everything, and nothing that the phone wrote after it was taken out |
//!
//! The last line is there because a node that refuses everybody would pass the one before it. At the end nobody
//! has asked for a token server or for S3, and no server answers at its old port.
//!
//! The nodes run as `azctl dev up` makes them. They take no key of the test: whoever is let in has signed in.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use azlin_proto::outcome::Evidence;
use azlin_proto::units::{ByteSize, Millis};

use super::computers::{Came, Computer, OldDoor, Why};
use super::nodes::Nodes;
use super::relay::{Passed, Relay};
use super::report::Event;
use super::round::busy;
use super::tree::{self, Tree, Versions};
use super::Bench;
use crate::ctl::look;

/// How long a sync has until it is done, also when a server is killed meanwhile. AzDrive tries again every 30
/// seconds, and so does this test, sooner.
pub const DONE_WITHIN: Duration = Duration::from_secs(300);
/// The pause between two tries.
const AGAIN: Duration = Duration::from_secs(2);
/// How long the file is that a removed device must not get. What a refusal costs on the line is far less.
const SECRET: ByteSize = ByteSize::mb(3);

/// The lines from the computers to the nodes. The signed map leads to them and to nothing else, so all that a
/// computer says to the storage over `azlin/1` is counted here.
pub struct Lines(Vec<(String, Relay)>);

/// What went over the lines, all nodes together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counted {
    pub up: u64,
    pub down: u64,
}

impl Lines {
    /// Lays a line to each node. They end when this is dropped, and then no computer reaches a node.
    ///
    /// # Errors
    /// The system gives no socket.
    pub fn to(nodes: &Nodes) -> Result<Lines, String> {
        let relay = |name: String| {
            let relay = Relay::behind(nodes.front(&name)?, nodes.door(&name)?.address);
            Ok((
                name.clone(),
                relay.map_err(|e| format!("a relay to {name}: {e}"))?,
            ))
        };
        let relays: Result<Vec<_>, String> = nodes.names().into_iter().map(relay).collect();
        Ok(Lines(relays?))
    }

    pub fn counted(&self) -> Counted {
        let passed = self.0.iter().map(|(_, relay)| relay.passed());
        passed.fold(Counted { up: 0, down: 0 }, |sum, passed| Counted {
            up: sum.up + passed.to_node,
            down: sum.down + passed.to_client,
        })
    }

    /// What went over each line, in the order of the nodes.
    pub fn each(&self) -> Vec<u64> {
        let went = |passed: Passed| passed.to_node + passed.to_client;
        self.0
            .iter()
            .map(|(_, relay)| went(relay.passed()))
            .collect()
    }

    /// The node over whose line the most went since `before`, an answer of [`Lines::each`].
    ///
    /// # Errors
    /// There is no node.
    pub fn busiest(&self, before: &[u64]) -> Result<String, String> {
        let went = self.each();
        let since = went.iter().zip(before).map(|(now, then)| now - then);
        let most = self.0.iter().zip(since).max_by_key(|(_, bytes)| *bytes);
        let most = most.map(|((name, _), _)| name.clone());
        most.ok_or_else(|| "the cluster has no node".to_string())
    }
}

/// A person with some computers, on the cluster of the test.
pub struct Household<'a, 'b> {
    pub bench: &'a mut Bench<'b>,
    pub name: String,
    program: PathBuf,
    old: OldDoor,
    /// Every content that each file ever had.
    pub versions: Versions,
}

impl<'a, 'b> Household<'a, 'b> {
    /// # Errors
    /// The system gives no port.
    pub async fn new(
        bench: &'a mut Bench<'b>,
        program: &Path,
        name: String,
    ) -> Result<Household<'a, 'b>, String> {
        Ok(Household {
            bench,
            name,
            program: program.to_path_buf(),
            old: OldDoor::open().await?,
            versions: Versions::default(),
        })
    }

    /// One more computer, which knows nobody yet.
    ///
    /// # Errors
    /// [`Computer::new`].
    pub async fn computer(&self, name: &str) -> Result<Computer, String> {
        let place = self.bench.files.device(&format!("{}-{name}", self.name))?;
        Computer::new(&self.program, name, place, &self.old).await
    }

    /// The first computer. It makes an account from the line of the storage.
    ///
    /// # Errors
    /// It is not signed in afterwards, or it has given no recovery code.
    pub async fn signs_up(&self, name: &str) -> Result<Computer, String> {
        let computer = self.computer(name).await?;
        let paper = computer.beside("recovery.txt");
        let (line, paper) = (self.bench.nodes.line()?, paper.display().to_string());
        let words = [
            "--storage",
            &line,
            "--name",
            "Anna",
            "--recovery-out",
            &paper,
        ];
        computer.does("signup", &words).await?;
        if !look::present(Path::new(&paper)).map_err(|e| format!("{e:#}"))? {
            return Err(format!("{name} has an account and no recovery code"));
        }
        Ok(computer)
    }

    /// One more computer, which has made its keys and written down the code that it shows. The answer has the file
    /// with the code.
    ///
    /// # Errors
    /// It gives no code.
    pub async fn shows_its_code(&self, name: &str) -> Result<(Computer, String), String> {
        let computer = self.computer(name).await?;
        let code = computer.beside("code.txt").display().to_string();
        let line = self.bench.nodes.line()?;
        computer
            .does("join", &["--storage", &line, "--out", &code])
            .await?;
        Ok((computer, code))
    }

    /// One more computer of the same person: `who` reads its code and lets it in. The second answer is the file
    /// that `who` gave it, with which it came in.
    ///
    /// # Errors
    /// It is not let in.
    pub async fn joins(&self, who: &Computer, name: &str) -> Result<(Computer, String), String> {
        let (computer, code) = self.shows_its_code(name).await?;
        let answer = computer.beside("answer.txt").display().to_string();
        let words = ["--code-file", &code, "--out", &answer, "--yes"];
        who.does("invite", &words).await?;
        computer.does("join", &["--code-file", &answer]).await?;
        Ok((computer, answer))
    }

    /// Writes down what came of a command, and what it moved.
    ///
    /// # Errors
    /// The disk.
    pub fn say(
        &self,
        computer: &Computer,
        verb: &str,
        came: &Came,
        moved: Counted,
        took: Duration,
    ) -> Result<(), String> {
        let said = match came {
            Came::Done(said) => said.to_string(),
            Came::NotDone { text, .. } => text.clone(),
            Came::Killed => "killed".to_string(),
        };
        self.bench.files.say(&Event::Computer {
            computer: computer.name(),
            verb,
            said: &said,
            up: moved.up,
            down: moved.down,
            after_ms: Millis::from_duration(took),
        })
    }

    /// Syncs until a pass says that it has done everything, as the app does. The answer is what went over the
    /// lines meanwhile.
    ///
    /// # Errors
    /// Not within [`DONE_WITHIN`], or the storage does not know this computer.
    pub async fn syncs_until_done(
        &self,
        computer: &Computer,
        lines: &Lines,
    ) -> Result<Counted, String> {
        let (started, before) = (Instant::now(), lines.counted());
        loop {
            let begun = Instant::now();
            let left = DONE_WITHIN.saturating_sub(started.elapsed());
            let came = computer.syncs(left, Arc::default()).await?;
            let moved = since(before, lines.counted());
            self.say(computer, "sync", &came, moved, begun.elapsed())?;
            let why = match came {
                Came::Done(_) => return Ok(moved),
                Came::NotDone {
                    why: Why::SignedOut,
                    text,
                } => return Err(format!("{} is signed out: {text}", computer.name())),
                Came::NotDone { text, .. } => text,
                Came::Killed => "it was killed, and not by this step".to_string(),
            };
            if started.elapsed() + AGAIN > DONE_WITHIN {
                return Err(format!(
                    "{} has not synced its folder within {} s ({}): {why}",
                    computer.name(),
                    DONE_WITHIN.as_secs(),
                    busy()
                ));
            }
            tokio::time::sleep(AGAIN).await;
        }
    }

    /// Syncs `from` and then `to`, and compares every byte of the two folders.
    ///
    /// # Errors
    /// They differ.
    pub async fn same_on_both(
        &mut self,
        from: &Computer,
        to: &Computer,
        lines: &Lines,
    ) -> Result<Tree, String> {
        let tree = Tree::of(&from.folder())?;
        self.versions.note(&tree);
        self.syncs_until_done(from, lines).await?;
        self.syncs_until_done(to, lines).await?;
        self.are_the_same(from, to)?;
        // the sync has not changed the folder that it read
        tree.same_as(&Tree::of(&from.folder())?)
            .map_err(|why| format!("{}, whose folder nobody touched: {why}", from.name()))?;
        Ok(tree)
    }

    /// # Errors
    /// The folders differ.
    pub fn are_the_same(&self, from: &Computer, to: &Computer) -> Result<(), String> {
        let same = Tree::of(&from.folder())?.same_as(&Tree::of(&to.folder())?);
        same.map_err(|why| {
            format!(
                "both said that they are done, and what {} has is not on {}: {why}",
                from.name(),
                to.name()
            )
        })
    }

    /// At the end: nobody has asked at the old door, and no node has one.
    ///
    /// # Errors
    /// One did, or one has.
    pub async fn the_old_door_is_gone(&self) -> Result<(), String> {
        self.old.nobody_came()?;
        self.bench.nodes.no_old_door().await
    }
}

pub fn since(before: Counted, now: Counted) -> Counted {
    Counted {
        up: now.up.saturating_sub(before.up),
        down: now.down.saturating_sub(before.down),
    }
}

/// # Errors
/// Fewer bytes than the files have went over `azlin/1`, so they took another way.
pub fn went_over(what: &str, moved: u64, tree: &Tree) -> Result<(), String> {
    if moved >= tree.bytes() {
        return Ok(());
    }
    Err(format!(
        "{what}: the files have {} bytes that cannot be made smaller, and {moved} bytes went over azlin/1",
        tree.bytes()
    ))
}

/// The test.
///
/// # Errors
/// A step does not come to what the table above says.
pub async fn round(bench: &mut Bench<'_>, program: &Path, round: u32) -> Result<Evidence, String> {
    let mut house = Household::new(bench, program, format!("way-{round}")).await?;
    let lines = Lines::to(&house.bench.nodes)?;
    let text = format!("round {round}");

    let laptop = house.signs_up("laptop").await?;
    tree::first(&laptop.folder(), &text)?;
    let whole = Tree::of(&laptop.folder())?;
    let up = house.syncs_until_done(&laptop, &lines).await?;
    went_over("the first sync", up.up, &whole)?;

    let (phone, answer) = house.joins(&laptop, "phone").await?;
    let down = house.syncs_until_done(&phone, &lines).await?;
    house.are_the_same(&laptop, &phone)?;
    went_over("the first sync of the phone", down.down, &whole)?;

    // the other way round, with every kind of change
    tree::write(
        &phone.folder(),
        "from the phone.bin",
        ByteSize::mb(2),
        &text,
    )?;
    tree::write(&phone.folder(), "read me.txt", ByteSize::new(31), "changed")?;
    remove(&phone, "photos/2026/07.jpg")?;
    let both = house.same_on_both(&phone, &laptop, &lines).await?;
    if both.has("photos/2026/07.jpg") || !both.has("from the phone.bin") {
        return Err("the changes of the phone are not in its own folder".to_string());
    }

    not_let_in(&house, &lines, &answer).await?;

    laptop.does("lockdown", &["--yes"]).await?;
    let before = Tree::of(&phone.folder())?;
    tree::write(&laptop.folder(), "after.bin", SECRET, &text)?;
    house.versions.note(&Tree::of(&laptop.folder())?);
    house.syncs_until_done(&laptop, &lines).await?;
    let asked = gets_nothing(&house, &phone, &lines, &before, &answer).await?;

    let (tablet, _) = house.joins(&laptop, "tablet").await?;
    let last = house.same_on_both(&laptop, &tablet, &lines).await?;
    if last.has(LATE) || !last.has("after.bin") {
        return Err(format!(
            "what the phone wrote after it was taken out is on the drive, or the laptop's file is not: {}",
            last.files()
        ));
    }
    house.the_old_door_is_gone().await?;
    let detail = format!(
        "{} files on three computers, {asked} questions of a removed one refused",
        last.files()
    );
    Evidence::looked(last.files(), "files", detail)
}

/// A computer whose code nobody has read comes with the answer that was for another one: it knows the numbers of
/// the account and of the person.
///
/// # Errors
/// It is in, or it was refused without a node.
async fn not_let_in(house: &Household<'_, '_>, lines: &Lines, answer: &str) -> Result<(), String> {
    let (stranger, _) = house.shows_its_code("stranger").await?;
    let questions: [(&str, &[&str]); 2] = [("join", &["--code-file", answer]), ("ls", &[])];
    for (verb, more) in questions {
        let (started, at) = (Instant::now(), lines.counted());
        let came = stranger.asks(verb, more).await?;
        let moved = since(at, lines.counted());
        house.say(&stranger, verb, &came, moved, started.elapsed())?;
        let what = format!("{verb} of a computer that nobody has let in");
        refused(&what, &came, &[Why::SignedOut, Why::Other])?;
        if verb == "join" && moved.up == 0 {
            return Err(format!("{what} was refused, and no node was asked"));
        }
    }
    Ok(())
}

/// What the removed device writes, which nobody may ever see.
const LATE: &str = "late.bin";

/// Asks for everything in the name of a computer that was taken out. The answer is how many questions that were.
///
/// # Errors
/// It got something, or it heard something else than that it is signed out.
async fn gets_nothing(
    house: &Household<'_, '_>,
    phone: &Computer,
    lines: &Lines,
    before: &Tree,
    answer: &str,
) -> Result<usize, String> {
    tree::write(&phone.folder(), LATE, ByteSize::kb(400), "late")?;
    let stolen = phone.beside("stolen.bin");
    let into = stolen.display().to_string();
    let folder = phone.folder().display().to_string();
    let questions: [(&str, &[&str]); 6] = [
        ("ls", &[]),
        ("down", &["after.bin", &into]),
        // an old file, too: it was the phone's own once, and is no longer
        ("down", &["film.bin", &into]),
        ("sync", &[&folder]),
        ("refresh", &[]),
        ("join", &["--code-file", answer]),
    ];
    for (verb, more) in questions {
        let (started, at) = (Instant::now(), lines.counted());
        let came = phone.asks(verb, more).await?;
        let moved = since(at, lines.counted());
        house.say(phone, verb, &came, moved, started.elapsed())?;
        // coming in again is no question of a computer that is signed in, so its refusal has no name of its own
        let reasons: &[Why] = match verb {
            "join" => &[Why::SignedOut, Why::Other],
            _ => &[Why::SignedOut],
        };
        let what = format!("{verb} of a computer that was taken out");
        refused(&what, &came, reasons)?;
        if moved.down >= SECRET.get() {
            return Err(format!(
                "{verb}: it was refused, and {} bytes went to it",
                moved.down
            ));
        }
        if look::present(&stolen).map_err(|e| format!("{e:#}"))? {
            return Err(format!("{verb}: it was refused, and {into} is there"));
        }
    }
    remove(phone, LATE)?;
    before
        .same_as(&Tree::of(&phone.folder())?)
        .map_err(|why| format!("the folder of a computer that was taken out changed: {why}"))?;
    Ok(questions.len())
}

/// # Errors
/// The command did its work, or it gave another reason.
fn refused(what: &str, came: &Came, reasons: &[Why]) -> Result<(), String> {
    match came {
        Came::NotDone { why, .. } if reasons.contains(why) => Ok(()),
        other => Err(format!(
            "{what}: {other:?}, and it must be refused as {reasons:?}"
        )),
    }
}

/// Deletes a file of a computer's folder, as the person does.
///
/// # Errors
/// It was not there.
pub fn remove(computer: &Computer, name: &str) -> Result<(), String> {
    let path = computer.folder().join(name);
    std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
#[path = "devices_tests.rs"]
mod tests;

//! One order of the owner's computer, on a server that was started from the ISO.
//!
//! The work is that of `azlin-node-setup`, the program that does it in the rescue system of a provider: the signature of the order, its number, the disk
//! that has to be as the person was shown it, the signature of the image, writing, reading back. Nothing of that is written a second time here, so a disk
//! is written only by an order that names it and all that was on it. This file has the few things that are different on the ISO:
//!
//! | asks for | in a rescue system | here |
//! |---|---|---|
//! | the file of the program | `/proc/self/exe` | the words that stand for the release, because the program is a part of the kernel |
//! | the addresses of the server | the program `ip` | what init wrote down |
//! | the restart | systemd, or the kernel | init, which starts the node on the disk and not the ISO once more |

use std::{
    fs::File,
    io::{self, Write as _},
    os::fd::AsFd as _,
    path::{Path, PathBuf},
};

use azlin_known::Read;
use azlin_node_setup::{
    server::{
        system::{self, Asked, Source, System},
        Least, Setup, Trust,
    },
    Order, RestartNo, DATA_LEAST, MEMORY_LEAST,
};
use azlin_orders::{
    answer_line,
    frame::Facts,
    server::{
        self,
        kernel::{self, Limit},
        Boot, CameBy, Fails, Home, Machine, Moment, NoTimer, Place, Right,
    },
    OrderSet as _, OsRng, Zeroizing,
};
use azlin_proto::iso_start::{stands_for_the_program, Asks};

use super::{network, FOLDER};
use crate::{
    contract::exit::Fault as Ends,
    util::{durable::DurableFile, safe_fs},
};

/// More than the longest word that comes first.
const WORD_MOST: usize = 16;
/// More than the names of all disks of a server.
const NAMES_MOST: u64 = 64 << 10;

/// Which disks an order had for itself: one line for each time, the newest last. `folder` is that of init's notes, here and below.
fn had(folder: &Path) -> PathBuf {
    folder.join("had")
}

/// The last order has been carried out: the server is to start from its disk.
#[must_use]
pub fn is_set_up(folder: &Path) -> PathBuf {
    folder.join("set-up")
}

/// The disks that orders had for themselves, for example `/dev/nvme0n1`. Empty when there was none.
#[must_use]
pub fn disks_had(folder: &Path) -> Vec<String> {
    safe_fs::read_regular_string(&had(folder), NAMES_MOST)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// `azinit setup`. The order comes on the standard input, with a word in front of it that says what it is, and the answer goes to the standard output.
pub fn main() -> i32 {
    crate::contract::exit::finish(one())
}

fn one() -> anyhow::Result<i32> {
    kernel::harden()?;
    std::env::set_current_dir("/")?;
    // without the buffer that the standard library puts in front of it: an order holds a join code, and that buffer is not wiped
    let mut input = File::from(io::stdin().as_fd().try_clone_to_owned()?);
    let asks = first_word(&mut input)?;
    let home = Home::new(Place::machine(), Order::NAME);
    let machine = OnTheIso(server::Real);
    let answer = match asks {
        Asks::Claim => answer_line(&server::claim(&home, &machine, &mut OsRng, &mut input)),
        Asks::Order => server::order(&mut setup(), &home, &machine, &mut input).line(),
    };
    let Some(answer) = answer else {
        return Ok(1);
    };
    let mut out = File::from(io::stdout().as_fd().try_clone_to_owned()?);
    out.write_all(answer.as_bytes())?;
    Ok(0)
}

/// What comes behind the word stays where it is.
fn first_word(input: &mut impl io::Read) -> anyhow::Result<Asks> {
    let mut word = Vec::with_capacity(WORD_MOST);
    let mut letter = [0_u8];
    while word.len() < WORD_MOST {
        input.read_exact(&mut letter)?;
        if letter == *b"\n" {
            return Asks::parse(&word)
                .ok_or_else(|| Ends::config("nobody knows what this order is"));
        }
        word.extend_from_slice(&letter);
    }
    Err(Ends::config("the order has no beginning"))
}

fn setup() -> Setup {
    Setup {
        system: Box::new(IsoSystem {
            system: system::Real,
            folder: PathBuf::from(FOLDER),
        }),
        top: PathBuf::from("/"),
        // the keys that this release trusts for its own updates too
        trust: Trust::Release(crate::s3d::upgrade::trusted_release_keys(&[])),
        least: Least {
            memory: MEMORY_LEAST,
            data: DATA_LEAST,
        },
    }
}

/// The machine as the frame of the orders sees it.
struct OnTheIso(server::Real);

impl Machine for OnTheIso {
    fn user(&self) -> u32 {
        self.0.user()
    }

    fn boot(&self) -> Read<Boot> {
        self.0.boot()
    }

    fn now(&self) -> Read<Moment> {
        self.0.now()
    }

    fn connected(&self) -> Read<Moment> {
        // there is no SSH here
        Read::NotThere
    }

    fn way_in(&self) -> Read<std::collections::BTreeSet<u16>> {
        Read::NotThere
    }

    fn came_by(&self) -> Read<CameBy> {
        Read::NotThere
    }

    fn own_file(&self) -> Read<Zeroizing<Vec<u8>>> {
        Read::Known(Zeroizing::new(stands_for_the_program(
            azlin_proto::version(),
        )))
    }

    fn limit(&self, limit: Limit) {
        self.0.limit(limit);
    }

    fn keep_only(&self, rights: &[Right]) -> io::Result<()> {
        self.0.keep_only(rights)
    }

    fn wake(&self, _name: &'static str) -> Result<(), NoTimer> {
        Err(NoTimer::NoSystemd)
    }

    fn rest(&self, _name: &'static str) -> Result<(), NoTimer> {
        Err(NoTimer::NoSystemd)
    }

    /// Another version of the program would be another ISO.
    fn ask(&self, _program: &Path) -> Result<Facts, Fails> {
        Err(Fails::NotStarted)
    }
}

/// The disks and the kernel as the set-up sees them.
struct IsoSystem<S> {
    system: S,
    /// Of init's notes.
    folder: PathBuf,
}

impl<S: System> System for IsoSystem<S> {
    fn network(&self, what: Asked) -> Read<String> {
        azlin_known::text_of(&network::file(&self.folder, what), 64 << 10)
    }

    fn open(&self, disk: &Path) -> io::Result<File> {
        self.system.open(disk)
    }

    /// init has to know afterwards which disk was written.
    fn open_alone(&self, disk: &Path) -> io::Result<File> {
        let file = self.system.open_alone(disk)?;
        note(&had(&self.folder), disk)?;
        Ok(file)
    }

    fn is_free(&self, device: &Path) -> io::Result<()> {
        self.system.is_free(device)
    }

    fn device(&self, disk: &File) -> io::Result<String> {
        self.system.device(disk)
    }

    fn read_from(&self, disk: &File, from: Source) -> io::Result<()> {
        self.system.read_from(disk, from)
    }

    fn new_partitions(&self, disk: &File) -> io::Result<()> {
        self.system.new_partitions(disk)
    }

    fn end_array(&self, state: &Path) -> io::Result<()> {
        self.system.end_array(state)
    }

    fn end_volume(&self, name: &str) -> io::Result<()> {
        self.system.end_volume(name)
    }

    fn end_swap(&self, device: &Path) -> io::Result<()> {
        self.system.end_swap(device)
    }

    fn wait(&self) {
        self.system.wait();
    }

    fn restart(&self) -> Result<(), RestartNo> {
        DurableFile::secret(is_set_up(&self.folder))
            .replace(b"")
            .map_err(|_| RestartNo::NotStarted)
    }
}

/// Puts `disk` behind the names in the file `list`. One order runs at a time, so nobody writes beside it.
fn note(list: &Path, disk: &Path) -> io::Result<()> {
    let before = match safe_fs::read_regular_string(list, NAMES_MOST) {
        Ok(before) => before,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    DurableFile::secret(list).replace(format!("{before}{}\n", disk.display()).as_bytes())
}

#[cfg(test)]
#[path = "orders_test.rs"]
pub(super) mod tests;

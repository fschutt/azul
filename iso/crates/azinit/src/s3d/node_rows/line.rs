//! The lines of init (`util::line`) between the store and the programs beside it that it asks.
//!
//! ```text
//!  store ══ rows ════► azinit rows ───► the control database
//!  store ══ copies ══► azinit copy ───► the other provider
//!  store ══ keys ════► azinit keys      which has the secret keys of the server
//! ```
//!
//! init makes the lines and gives each program its end. The store opens a wire for each question, and the program takes the wires one after
//! the other ([`Wires`]). Neither side can find the other one in another way.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use super::talk::{Opens, Stream};
use crate::contract::started::{LineEnd, LineName, Lines};
use crate::s3d::keyholder::far::Connects;
#[cfg(target_os = "linux")]
use crate::util::line::Line;

/// How long a program waits after something on its line that is no wire. init has the other end as well, so a line never ends while the node
/// runs, and a store that was taken over cannot make a program spin.
const AFTER_NONSENSE: Duration = Duration::from_millis(100);
/// After so many in a row, about ten seconds, the program ends and init starts it again.
#[cfg(target_os = "linux")]
const NONSENSE_MOST: u32 = 100;

/// The programs that work beside a store. What is None the store does itself.
#[derive(Clone, Default)]
pub struct Beside {
    /// Asks the control database.
    pub rows: Option<Arc<dyn Opens>>,
    /// Copies to the other provider.
    pub copies: Option<Arc<dyn Opens>>,
    /// Has the secret keys of the server.
    pub keys: Option<Arc<dyn Connects>>,
}

impl Beside {
    /// Takes the store's ends of these lines. Call it in a runtime.
    ///
    /// # Errors
    /// init sent something else than the end of a line.
    pub fn take(lines: &mut Lines) -> io::Result<Beside> {
        let mut opens = |name| lines.take(name).map(opens).transpose();
        Ok(Beside {
            rows: opens(LineName::Rows)?,
            copies: opens(LineName::Copies)?,
            keys: lines.take(LineName::Keys).map(connects).transpose()?,
        })
    }
}

#[cfg(target_os = "linux")]
impl Opens for Line {
    fn open(&self) -> io::Result<Box<dyn Stream>> {
        Ok(Box::new(Line::open(self)?))
    }
}

#[cfg(target_os = "linux")]
fn opens(end: LineEnd) -> io::Result<Arc<dyn Opens>> {
    Ok(Arc::new(Line::of(end)?))
}

/// A question about a key waits on its own thread, because the libraries that want an answer cannot wait in another way.
#[cfg(target_os = "linux")]
fn connects(end: LineEnd) -> io::Result<Arc<dyn Connects>> {
    Ok(Arc::new(Line::of(end)?))
}

#[cfg(not(target_os = "linux"))]
fn connects(_: LineEnd) -> io::Result<Arc<dyn Connects>> {
    Err(no_line())
}

#[cfg(not(target_os = "linux"))]
fn opens(_: LineEnd) -> io::Result<Arc<dyn Opens>> {
    Err(no_line())
}

#[cfg(not(target_os = "linux"))]
fn no_line() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "only init makes a line, and it runs on Linux",
    )
}

/// The wires that the store opens, at the end of a program beside it.
pub struct Wires {
    #[cfg(target_os = "linux")]
    line: Line,
}

impl Wires {
    /// The wires of the line with this name. Call it in a runtime.
    ///
    /// # Errors
    /// init gave no end of this line, or something else.
    #[cfg(target_os = "linux")]
    pub fn of(lines: &mut Lines, name: LineName) -> io::Result<Wires> {
        let end = lines.take(name).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("init gave no line `{}`", name.word()),
            )
        })?;
        Ok(Wires {
            line: Line::of(end)?,
        })
    }

    /// The wires of the line with this name.
    ///
    /// # Errors
    /// There is none on this system.
    #[cfg(not(target_os = "linux"))]
    pub fn of(_: &mut Lines, _: LineName) -> io::Result<Wires> {
        Err(no_line())
    }

    /// The next wire. It waits for as long as the store asks nothing.
    ///
    /// # Errors
    /// The line gives nothing but errors. A few are passed over: something that is no wire can come from a store that was taken over, and its
    /// next start asks properly again.
    #[cfg(target_os = "linux")]
    pub async fn next(&self) -> io::Result<Option<Box<dyn Stream>>> {
        let mut nonsense = 0u32;
        loop {
            let why = match self.line.opened().await {
                Ok(wire) => return Ok(Some(Box::new(wire))),
                Err(why) => why,
            };
            if nonsense == 0 {
                log::warn!(target: "azlin::line", "something on the line of the store that is no wire: {why}");
            }
            nonsense += 1;
            if nonsense >= NONSENSE_MOST {
                return Err(why);
            }
            tokio::time::sleep(AFTER_NONSENSE).await;
        }
    }

    /// The next wire.
    ///
    /// # Errors
    /// There is none on this system.
    #[cfg(not(target_os = "linux"))]
    pub async fn next(&self) -> io::Result<Option<Box<dyn Stream>>> {
        tokio::time::sleep(AFTER_NONSENSE).await;
        Err(no_line())
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "line_test.rs"]
mod tests;

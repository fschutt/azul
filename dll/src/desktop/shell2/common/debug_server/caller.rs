//! Whose program asks the debug server: the account behind the other end of a connection.
//!
//! A link with a one-time word is an argument of the program that opens it, so it stands in the list of programs while the browser starts.
//! Another account of the computer that watches the list could ask with the word before the browser does. Linux says which account a
//! connection inside the computer belongs to (`/proc/net/tcp`), so a link is traded there with the person's own programs only.

use std::net::TcpStream;

/// Who is at the other end of a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    /// A program of the account that this app runs under, or of root, who can read everything of the app anyway.
    OwnAccount,
    /// A program of another account of this computer.
    OtherAccount,
    /// The system does not say. It is no Linux, or no program on this system holds the other end (a browser of Windows that asks a program
    /// in WSL).
    NotTold,
    /// The system says it, and it could not be read just now. That is no [`Self::NotTold`]: another account can bring it about, for example
    /// with so many connections that this app has no file handle left.
    NotRead,
}

/// A table of the system, as it was read.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, PartialEq, Eq)]
enum Table {
    Text(String),
    /// The system has no such table (no IPv6), or shows it to no program like this one (a sandbox).
    NotShown,
    /// It is there and could not be read.
    NotRead,
}

#[cfg(any(target_os = "linux", test))]
fn read(path: &std::path::Path) -> Table {
    use std::io::ErrorKind;
    match std::fs::read_to_string(path) {
        Ok(text) => Table::Text(text),
        Err(why) if matches!(why.kind(), ErrorKind::NotFound | ErrorKind::PermissionDenied) => Table::NotShown,
        Err(_) => Table::NotRead,
    }
}

/// Who asks over `stream`.
#[cfg(target_os = "linux")]
#[must_use]
pub fn of(stream: &TcpStream) -> Caller {
    use std::{net::SocketAddr, path::Path};
    match (stream.peer_addr(), stream.local_addr()) {
        (Ok(SocketAddr::V4(theirs)), Ok(SocketAddr::V4(ours))) => {
            // (a program may ask 127.0.0.1 over a socket of IPv6, which stands in the second table)
            in_tables([read(Path::new("/proc/net/tcp")), read(Path::new("/proc/net/tcp6"))], theirs, ours)
        }
        // the server listens on 127.0.0.1 only
        (Ok(_), Ok(_)) => Caller::NotTold,
        (Err(_), _) | (_, Err(_)) => Caller::NotRead,
    }
}

/// Who asks over `stream`.
#[cfg(not(target_os = "linux"))]
#[must_use]
pub fn of(_stream: &TcpStream) -> Caller {
    Caller::NotTold
}

/// [`look_up`] in both tables. One that could not be read might have the line, so there is no answer without it.
#[cfg(any(target_os = "linux", test))]
fn in_tables(tables: [Table; 2], theirs: std::net::SocketAddrV4, ours: std::net::SocketAddrV4) -> Caller {
    let mut lines = String::new();
    for table in tables {
        match table {
            Table::Text(text) => lines.push_str(&text),
            Table::NotShown => {}
            Table::NotRead => return Caller::NotRead,
        }
    }
    look_up(&lines, theirs, ours)
}

/// Who holds the end `theirs` of the connection to `ours`, in the text of the system's tables. A connection inside the computer has a line
/// for each end:
///
/// ```text
///   sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
///    3: 0100007F:C350 0100007F:A028 01 00000000:00000000 00:00000000 00000000  1000        0 41217 1 ...
/// ```
#[cfg(any(target_os = "linux", test))]
fn look_up(table: &str, theirs: std::net::SocketAddrV4, ours: std::net::SocketAddrV4) -> Caller {
    /// The state of a connection that both ends hold open.
    const ESTABLISHED: &str = "01";
    // The state and the account of the line whose own end is `local`.
    let line_of = |local: std::net::SocketAddrV4, remote: std::net::SocketAddrV4| {
        table.lines().find_map(|line| {
            let mut words = line.split_whitespace().skip(1);
            let (own_end, other_end) = (words.next()?, words.next()?);
            if !is_written(own_end, local) || !is_written(other_end, remote) {
                return None;
            }
            // (between the state and the account: the queues, the timer, the repeats)
            Some((words.next()?, words.nth(3)?))
        })
    };
    match (line_of(theirs, ours), line_of(ours, theirs)) {
        // A connection that its program has let go is listed under account 0 too, so root counts only while it holds on.
        (Some((state, account)), Some((_, own))) if account == own || (account == "0" && state == ESTABLISHED) => Caller::OwnAccount,
        (Some(_), Some(_)) => Caller::OtherAccount,
        (None, _) | (Some(_), None) => Caller::NotTold,
    }
}

/// Whether `text` is `address` as the tables write it: the bytes of the address as numbers of this processor, then the port, all in hex. The
/// table of IPv6 has the same address behind `::ffff:`.
#[cfg(any(target_os = "linux", test))]
fn is_written(text: &str, address: std::net::SocketAddrV4) -> bool {
    let short = format!("{:08X}:{:04X}", u32::from_ne_bytes(address.ip().octets()), address.port());
    let before = format!("{:016X}{:08X}", 0, u32::from_ne_bytes([0, 0, 0xff, 0xff]));
    text == short || text.strip_prefix(before.as_str()) == Some(short.as_str())
}

#[cfg(test)]
#[path = "caller_test.rs"]
mod caller_test;

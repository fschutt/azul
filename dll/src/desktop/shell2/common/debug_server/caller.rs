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
    /// with so many connections that this app has no file handle left, or by letting go of its end before the tables are read.
    NotRead,
}

/// A table of the system, as it was read.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, PartialEq, Eq)]
enum Table {
    Text(String),
    /// The system has no such table (no IPv6).
    Missing,
    /// The system shows it to no program like this one (a sandbox).
    Forbidden,
    /// It is there and could not be read.
    NotRead,
}

#[cfg(any(target_os = "linux", test))]
fn read(path: &std::path::Path) -> Table {
    use std::io::ErrorKind;
    match std::fs::read_to_string(path) {
        Ok(text) => Table::Text(text),
        Err(why) if why.kind() == ErrorKind::NotFound => Table::Missing,
        Err(why) if why.kind() == ErrorKind::PermissionDenied => Table::Forbidden,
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

/// [`look_up`] in both tables. One that could not be read might have the line, so there is no answer without it; the same is true of one that
/// is forbidden while its neighbour is shown and has no line for them.
#[cfg(any(target_os = "linux", test))]
fn in_tables(tables: [Table; 2], theirs: std::net::SocketAddrV4, ours: std::net::SocketAddrV4) -> Caller {
    match tables {
        [Table::NotRead, _] | [_, Table::NotRead] => Caller::NotRead,
        [Table::Text(first), Table::Text(second)] => look_up(&[first.as_str(), second.as_str()], theirs, ours),
        [Table::Text(only), Table::Missing] | [Table::Missing, Table::Text(only)] => look_up(&[only.as_str()], theirs, ours),
        [Table::Text(only), Table::Forbidden] | [Table::Forbidden, Table::Text(only)] => match look_up(&[only.as_str()], theirs, ours) {
            Caller::NotTold | Caller::NotRead => Caller::NotRead,
            told @ (Caller::OwnAccount | Caller::OtherAccount) => told,
        },
        [Table::Missing | Table::Forbidden, Table::Missing | Table::Forbidden] => Caller::NotTold,
    }
}

/// Who holds the end `theirs` of the connection to `ours`, in the text of the tables that the system showed. A connection inside the computer has a line
/// for each end:
///
/// ```text
///   sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
///    3: 0100007F:C350 0100007F:A028 01 00000000:00000000 00:00000000 00000000  1000        0 41217 1 ...
/// ```
///
/// A connection that its program has let go of stands there with account 0 and inode 0, whoever the program was: that is nobody's end, and in
/// particular not root's. Without the line of `ours` the connection was gone before the tables were read, which the program at the other end
/// can bring about, so they say nothing about it. With that line alone, no program of this system holds the other end.
#[cfg(any(target_os = "linux", test))]
fn look_up(tables: &[&str], theirs: std::net::SocketAddrV4, ours: std::net::SocketAddrV4) -> Caller {
    // The account and the inode of the line whose own end is `local`.
    let line_of = |local: std::net::SocketAddrV4, remote: std::net::SocketAddrV4| {
        tables.iter().flat_map(|table| table.lines()).find_map(|line| {
            let mut words = line.split_whitespace().skip(1);
            let (own_end, other_end) = (words.next()?, words.next()?);
            if !is_written(own_end, local) || !is_written(other_end, remote) {
                return None;
            }
            // (before the account: the state, the queues, the timer, the repeats; behind it: the timeout)
            Some((words.nth(4)?, words.nth(1)?))
        })
    };
    match (line_of(theirs, ours), line_of(ours, theirs)) {
        (Some((_, "0")), Some(_)) => Caller::OtherAccount,
        (Some((account, _)), Some((own, _))) if account == own || account == "0" => Caller::OwnAccount,
        (Some(_), Some(_)) => Caller::OtherAccount,
        (None, Some(_)) => Caller::NotTold,
        (None | Some(_), None) => Caller::NotRead,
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

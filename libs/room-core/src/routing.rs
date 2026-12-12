//! Which connections a chat record goes to (ARCHITECTURE.md of AzMeet, "Chat over the peers"):
//! pure functions over connection handles, so AzMeet's call and AzChat's chat-only connections
//! use one rule. A record goes to every connection of its room - the call's participants when it
//! is the call's room, and the room's chat connections - but the one it came from; a connection
//! carries the chat of the room it was made for and nothing else.

/// The connections a record of `room` goes to: the call's participants (`remotes`) when `room`
/// is the call's, and the chat connections of `room` (`conns`: handle, room), but `except`.
pub fn targets_of(
    call_room: Option<&str>,
    remotes: &[u64],
    conns: &[(u64, &str)],
    room: &str,
    except: Option<u64>,
) -> Vec<u64> {
    let call: &[u64] = if call_room == Some(room) { remotes } else { &[] };
    call.iter()
        .copied()
        .chain(conns.iter().filter(|(_, r)| *r == room).map(|(h, _)| *h))
        .filter(|h| Some(*h) != except)
        .collect()
}

/// The room whose chat connection `conn` carries: the call's for one of its participants, the
/// room it was made for for a chat connection, `None` for any other.
pub fn room_of_conn<'a>(
    call_room: Option<&'a str>,
    remotes: &[u64],
    conns: &[(u64, &'a str)],
    conn: u64,
) -> Option<&'a str> {
    if remotes.contains(&conn) {
        return call_room;
    }
    conns.iter().find(|(h, _)| *h == conn).map(|(_, r)| *r)
}

#[cfg(test)]
#[path = "routing_test.rs"]
mod routing_test;

//! The frame around a message: the word `ROUGHTIM`, the length of the message, the message (RFC 10049, section 5).

/// The first eight bytes of every packet.
const MAGIC: [u8; 8] = *b"ROUGHTIM";

/// The word and the length.
pub const FRAME: usize = 12;

/// What is wrong with the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PacketFault {
    /// It does not begin with `ROUGHTIM`. The protocol that had this name before the RFC has no such word.
    #[error("this is not a Roughtime packet")]
    NotRoughtime,
    /// The packet is shorter or longer than it says. Over UDP a packet is one message.
    #[error("the packet says {says} bytes and has {has}")]
    Length {
        /// What the frame says.
        says: u32,
        /// What is there.
        has: usize,
    },
}

/// Puts the frame around a message.
pub(crate) fn frame(message: &[u8]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(FRAME + message.len());
    packet.extend_from_slice(&MAGIC);
    packet.extend_from_slice(
        &u32::try_from(message.len())
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    packet.extend_from_slice(message);
    packet
}

/// Takes the message out of its frame.
pub fn unframe(packet: &[u8]) -> Result<&[u8], PacketFault> {
    let rest = packet
        .strip_prefix(&MAGIC)
        .ok_or(PacketFault::NotRoughtime)?;
    let (length, message) = rest
        .split_first_chunk::<4>()
        .ok_or(PacketFault::NotRoughtime)?;
    let says = u32::from_le_bytes(*length);
    if usize::try_from(says) == Ok(message.len()) {
        Ok(message)
    } else {
        Err(PacketFault::Length {
            says,
            has: message.len(),
        })
    }
}

#[cfg(test)]
#[path = "packet_test.rs"]
mod packet_test;

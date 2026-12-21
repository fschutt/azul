//! A voice message as a file: Opus packets of 20 ms in an Ogg container (RFC 3533, RFC 7845), the file every player knows, and the
//! picture of its loudness. Plain Rust, tested without a sound card.

/// The rate Opus counts in.
pub(crate) const RATE: u32 = 48_000;
/// What the encoder is asked for: speech is clear at it, and a minute stays under the size of a file inside a message.
pub(crate) const KBPS: u32 = 24;
/// The samples of a packet (20 ms).
const PACKET_SAMPLES: u64 = 960;
/// The samples a player leaves out at the start (what the encoder looks ahead).
const PRE_SKIP: u16 = 312;
/// The longest voice message (ms).
pub(crate) const MAX_MS: u64 = 60_000;
/// The most packets of a message that are read: five minutes, whoever wrote it.
const MAX_PACKETS: usize = 15_000;
/// The packets of a page: a second.
const PAGE_PACKETS: usize = 50;
/// The bars of the picture.
pub(crate) const BARS: usize = 48;

/// Ogg's checksum: polynomial 0x04c11db7, no reflection, no final xor.
fn crc(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0, |mut crc: u32, b| {
        crc ^= u32::from(*b) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 == 0 { crc << 1 } else { (crc << 1) ^ 0x04c1_1db7 };
        }
        crc
    })
}

/// One page: its packets whole, `flags` 2 for the first page, 4 for the last. A packet of a voice message is far below the 255
/// segments a page can hold.
fn page(out: &mut Vec<u8>, number: u32, flags: u8, granule: u64, packets: &[&[u8]]) {
    let mut lacing: Vec<u8> = Vec::new();
    for p in packets {
        lacing.extend(std::iter::repeat_n(255, p.len() / 255));
        lacing.push((p.len() % 255) as u8);
    }
    let start = out.len();
    out.extend_from_slice(b"OggS\0");
    out.push(flags);
    out.extend_from_slice(&granule.to_le_bytes());
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend_from_slice(&number.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.push(lacing.len().min(255) as u8);
    out.extend_from_slice(&lacing);
    for p in packets {
        out.extend_from_slice(p);
    }
    let sum = crc(&out[start..]).to_le_bytes();
    out[start + 22..start + 26].copy_from_slice(&sum);
}

/// The packets as an Ogg Opus file.
pub(crate) fn write(packets: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut head = b"OpusHead\x01\x01".to_vec();
    head.extend_from_slice(&PRE_SKIP.to_le_bytes());
    head.extend_from_slice(&RATE.to_le_bytes());
    head.extend_from_slice(&[0, 0, 0]);
    page(&mut out, 0, 2, 0, &[&head]);
    let mut tags = b"OpusTags".to_vec();
    tags.extend_from_slice(&6_u32.to_le_bytes());
    tags.extend_from_slice(b"AzChat");
    tags.extend_from_slice(&0_u32.to_le_bytes());
    page(&mut out, 1, 0, 0, &[&tags]);
    let pages = packets.len().div_ceil(PAGE_PACKETS);
    // a packet too long for a page is none of this encoder's
    for (i, chunk) in packets.chunks(PAGE_PACKETS).enumerate() {
        let mut room = 255_usize;
        let whole: Vec<&[u8]> = chunk
            .iter()
            .map(Vec::as_slice)
            .take_while(|p| {
                let need = p.len() / 255 + 1;
                let fits = need <= room;
                room = room.saturating_sub(need);
                fits
            })
            .collect();
        let done = (i * PAGE_PACKETS + chunk.len()) as u64 * PACKET_SAMPLES;
        page(&mut out, i as u32 + 2, if i + 1 == pages { 4 } else { 0 }, done, &whole);
    }
    out
}

/// The Opus packets of an Ogg file; none when it is something else, or damaged.
pub(crate) fn read(bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    let mut packets: Vec<Vec<u8>> = Vec::new();
    let mut open: Vec<u8> = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let head = bytes.get(at..at + 27)?;
        if !head.starts_with(b"OggS\0") {
            return None;
        }
        let segments = usize::from(head[26]);
        let lacing = bytes.get(at + 27..at + 27 + segments)?;
        let mut from = at + 27 + segments;
        for len in lacing {
            let to = from + usize::from(*len);
            open.extend_from_slice(bytes.get(from..to)?);
            from = to;
            if *len < 255 {
                packets.push(std::mem::take(&mut open));
                if packets.len() > MAX_PACKETS {
                    return None;
                }
            }
        }
        at = from;
    }
    let sound = packets.len() > 2 && packets[0].starts_with(b"OpusHead") && packets[1].starts_with(b"OpusTags");
    sound.then(|| packets.split_off(2))
}

/// How long so many packets are, ms.
pub(crate) fn length_ms(packets: usize) -> u64 {
    packets as u64 * 20
}

/// The loudness of a recording as letters, `a` silence to `z` the loudest it has: what a message carries.
pub(crate) fn wave_text(levels: &[f32]) -> String {
    if levels.is_empty() {
        return String::new();
    }
    let loudest = levels.iter().copied().fold(0.02_f32, f32::max);
    let bars = BARS.min(levels.len());
    (0..bars)
        .map(|i| {
            let part = &levels[i * levels.len() / bars..((i + 1) * levels.len() / bars).max(i * levels.len() / bars + 1)];
            let level = part.iter().copied().fold(0.0_f32, f32::max) / loudest;
            char::from(b'a' + (level.clamp(0.0, 1.0).sqrt() * 25.0).round() as u8)
        })
        .collect()
}

/// The heights of the bars for a picture `height` px tall.
pub(crate) fn bars(wave: &str, height: f32) -> Vec<f32> {
    wave.bytes()
        .filter(u8::is_ascii_lowercase)
        .take(azul_room_core::entry::MAX_WAVE_BARS)
        .map(|b| 3.0 + f32::from(b - b'a') / 25.0 * (height - 3.0))
        .collect()
}

#[cfg(test)]
#[path = "voice_test.rs"]
mod voice_test;

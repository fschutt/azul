//! The bytes of a session's frames: `[magic][version][tag][fields]`, in the encoding of `wire.rs` (little endian, strings and lists with
//! their length first). The magic is another one than the phone's, so that neither end can take the other's frames for its own.
//!
//! DECODING IS TOTAL, as the phone's: any bytes are a frame or a [`DecodeError`], a length is checked against its cap before anything is
//! reserved for it, and nothing may follow a frame.

use crate::access::ScreenId;
use crate::frame::{is_safe_relative_path, Role};
use crate::limits::{GIFT_PART_BYTES, MAX_GIFT_NAME_BYTES, MAX_NAME_BYTES, MAX_PAGE_COUNT, MAX_PATH_BYTES, MAX_SCREENS, MAX_SESSION_FRAME_BYTES, MAX_VERSION_BYTES};
use crate::session_frame::{Greeting, Hold, Refused, ScreenCard, Talk};
use crate::wire::{DecodeError, EncodeError, Reader, Writer};

/// The first byte of every frame of a session.
pub const SESSION_MAGIC: u8 = 0xA9;
/// The version of the encoding, the second byte.
pub const SESSION_WIRE_VERSION: u8 = 1;
/// The longest project hash.
const MAX_PROJECT_BYTES: usize = 32;

mod tag {
    pub const GREETING: u8 = 1;
    pub const ASK: u8 = 2;
    pub const NUMBER: u8 = 3;
    pub const REVEAL: u8 = 4;
    pub const YES: u8 = 5;
    pub const NO: u8 = 6;
    pub const PING: u8 = 7;
    pub const PONG: u8 = 8;
    pub const LEAVE: u8 = 9;
    pub const SCREENS: u8 = 16;
    pub const CLAIM: u8 = 17;
    pub const CLAIMED: u8 = 18;
    pub const RELEASE: u8 = 19;
    pub const TAKEN_BACK: u8 = 20;
    pub const SHOW: u8 = 21;
    pub const OFFER: u8 = 22;
    pub const WANT: u8 = 23;
    pub const PART: u8 = 24;
    pub const GOT: u8 = 25;
    pub const NO_GIFT: u8 = 26;
}

fn tag_of(talk: &Talk) -> u8 {
    match talk {
        Talk::Greeting(_) => tag::GREETING,
        Talk::Ask { .. } => tag::ASK,
        Talk::Number { .. } => tag::NUMBER,
        Talk::Reveal { .. } => tag::REVEAL,
        Talk::Yes { .. } => tag::YES,
        Talk::No(_) => tag::NO,
        Talk::Ping => tag::PING,
        Talk::Pong => tag::PONG,
        Talk::Leave => tag::LEAVE,
        Talk::Screens(_) => tag::SCREENS,
        Talk::Claim { .. } => tag::CLAIM,
        Talk::Claimed { .. } => tag::CLAIMED,
        Talk::Release { .. } => tag::RELEASE,
        Talk::TakenBack { .. } => tag::TAKEN_BACK,
        Talk::Show { .. } => tag::SHOW,
        Talk::Offer { .. } => tag::OFFER,
        Talk::Want { .. } => tag::WANT,
        Talk::Part { .. } => tag::PART,
        Talk::Got { .. } => tag::GOT,
        Talk::NoGift { .. } => tag::NO_GIFT,
    }
}

/// The bytes of `talk`.
///
/// # Errors
/// A field over its cap, or a value the other side would refuse.
pub fn encode(talk: &Talk) -> Result<Vec<u8>, EncodeError> {
    let mut w = Writer { buf: vec![SESSION_MAGIC, SESSION_WIRE_VERSION, tag_of(talk)] };
    match talk {
        Talk::Greeting(g) => {
            w.u16(g.protocol);
            w.u16(g.min_protocol);
            w.string(&g.app_version, "app version", MAX_VERSION_BYTES)?;
            w.string(&g.computer, "computer", MAX_NAME_BYTES)?;
            w.string(&g.user, "user", MAX_NAME_BYTES)?;
            w.string(&g.project, "project", MAX_PROJECT_BYTES)?;
            w.bytes(&g.run.to_be_bytes());
        }
        Talk::Ask { promise } => w.bytes(promise),
        Talk::Number { number } | Talk::Reveal { number } => w.bytes(number),
        Talk::Yes { own } => w.u8(u8::from(*own)),
        Talk::No(why) => w.u8(match why {
            Refused::Declined => 0,
            Refused::NoAnswer => 1,
            Refused::Busy => 2,
            Refused::OtherProject => 3,
            Refused::Version => 4,
            Refused::Tampered => 5,
        }),
        Talk::Ping | Talk::Pong | Talk::Leave => {}
        Talk::Screens(cards) => {
            if cards.len() > MAX_SCREENS {
                return Err(EncodeError::TooLong { field: "screens", len: cards.len(), max: MAX_SCREENS });
            }
            w.u16(cards.len() as u16);
            for card in cards {
                w.u32(card.id.0);
                w.u8(card.role.tag());
                path(&mut w, &card.file)?;
                page(&mut w, card.page)?;
                page(&mut w, card.pages)?;
                w.u8(match card.hold {
                    Hold::Nobody => 0,
                    Hold::You => 1,
                    Hold::Another => 2,
                });
                w.bytes(&card.origin.to_be_bytes());
            }
        }
        Talk::Claim { screen } | Talk::Release { screen } | Talk::TakenBack { screen } => w.u32(screen.0),
        Talk::Claimed { screen, granted } => {
            w.u32(screen.0);
            w.u8(u8::from(*granted));
        }
        Talk::Show { screen, file, page: at } => {
            if file.is_empty() {
                return Err(EncodeError::BadValue { field: "file" });
            }
            w.u32(screen.0);
            path(&mut w, file)?;
            page(&mut w, *at)?;
        }
        Talk::Offer { gift, name, size, hash } => {
            w.u32(*gift);
            w.string(name, "gift name", MAX_GIFT_NAME_BYTES)?;
            w.u32(*size);
            w.bytes(hash);
        }
        Talk::Want { gift, from } => {
            w.u32(*gift);
            w.u32(*from);
        }
        Talk::Part { gift, from, bytes } => {
            if bytes.len() > GIFT_PART_BYTES {
                return Err(EncodeError::TooLong { field: "part", len: bytes.len(), max: GIFT_PART_BYTES });
            }
            w.u32(*gift);
            w.u32(*from);
            w.u16(bytes.len() as u16);
            w.bytes(bytes);
        }
        Talk::Got { gift } | Talk::NoGift { gift } => w.u32(*gift),
    }
    if w.buf.len() > MAX_SESSION_FRAME_BYTES {
        return Err(EncodeError::TooLong { field: "frame", len: w.buf.len(), max: MAX_SESSION_FRAME_BYTES });
    }
    Ok(w.buf)
}

fn path(w: &mut Writer, file: &str) -> Result<(), EncodeError> {
    if !is_safe_relative_path(file) {
        return Err(EncodeError::BadValue { field: "file" });
    }
    w.string(file, "file", MAX_PATH_BYTES)
}

fn page(w: &mut Writer, at: u32) -> Result<(), EncodeError> {
    if at > MAX_PAGE_COUNT {
        return Err(EncodeError::BadValue { field: "page" });
    }
    w.u32(at);
    Ok(())
}

fn read_path(r: &mut Reader<'_>) -> Result<String, DecodeError> {
    let file = r.string("file", MAX_PATH_BYTES)?;
    // a path that leaves the project is no path of a session: it is refused here, before anybody can look it up
    if is_safe_relative_path(&file) {
        Ok(file)
    } else {
        Err(DecodeError::BadValue { field: "file" })
    }
}

fn read_page(r: &mut Reader<'_>) -> Result<u32, DecodeError> {
    match r.u32("page")? {
        at if at <= MAX_PAGE_COUNT => Ok(at),
        _ => Err(DecodeError::BadValue { field: "page" }),
    }
}

fn read_u64(r: &mut Reader<'_>, field: &'static str) -> Result<u64, DecodeError> {
    Ok(r.take(8, field)?.iter().fold(0, |n, byte| (n << 8) | u64::from(*byte)))
}

fn read_number(r: &mut Reader<'_>) -> Result<[u8; 32], DecodeError> {
    let mut number = [0u8; 32];
    number.copy_from_slice(r.take(32, "number")?);
    Ok(number)
}

/// The frame in `bytes`. Total: no input panics.
///
/// # Errors
/// Why the bytes are no frame of a session. [`DecodeError::UnknownTag`] is a frame of a newer AzReview.
pub fn decode(bytes: &[u8]) -> Result<Talk, DecodeError> {
    if bytes.len() > MAX_SESSION_FRAME_BYTES {
        return Err(DecodeError::TooLarge { len: bytes.len(), max: MAX_SESSION_FRAME_BYTES });
    }
    let mut r = Reader::new(bytes);
    if r.u8("header")? != SESSION_MAGIC {
        return Err(DecodeError::BadMagic);
    }
    let version = r.u8("header")?;
    if version != SESSION_WIRE_VERSION {
        return Err(DecodeError::UnsupportedVersion { got: version, ours: SESSION_WIRE_VERSION });
    }
    let talk = match r.u8("header")? {
        tag::GREETING => Talk::Greeting(Greeting {
            protocol: r.u16("protocol")?,
            min_protocol: r.u16("protocol")?,
            app_version: r.string("app version", MAX_VERSION_BYTES)?,
            computer: r.string("computer", MAX_NAME_BYTES)?,
            user: r.string("user", MAX_NAME_BYTES)?,
            project: r.string("project", MAX_PROJECT_BYTES)?,
            run: read_u64(&mut r, "run")?,
        }),
        tag::ASK => Talk::Ask { promise: read_number(&mut r)? },
        tag::NUMBER => Talk::Number { number: read_number(&mut r)? },
        tag::REVEAL => Talk::Reveal { number: read_number(&mut r)? },
        tag::YES => Talk::Yes { own: r.flag("own")? },
        tag::NO => Talk::No(match r.u8("refusal")? {
            0 => Refused::Declined,
            1 => Refused::NoAnswer,
            2 => Refused::Busy,
            3 => Refused::OtherProject,
            4 => Refused::Version,
            5 => Refused::Tampered,
            _ => return Err(DecodeError::BadValue { field: "refusal" }),
        }),
        tag::PING => Talk::Ping,
        tag::PONG => Talk::Pong,
        tag::LEAVE => Talk::Leave,
        tag::SCREENS => {
            let count = r.count("screens", MAX_SCREENS)?;
            let mut cards: Vec<ScreenCard> = Vec::with_capacity(count);
            for _ in 0..count {
                let id = ScreenId(r.u32("screen")?);
                if cards.iter().any(|c| c.id == id) {
                    return Err(DecodeError::BadValue { field: "screen" });
                }
                cards.push(ScreenCard {
                    id,
                    role: Role::from_tag(r.u8("role")?).ok_or(DecodeError::BadValue { field: "role" })?,
                    file: read_path(&mut r)?,
                    page: read_page(&mut r)?,
                    pages: read_page(&mut r)?,
                    hold: match r.u8("hold")? {
                        0 => Hold::Nobody,
                        1 => Hold::You,
                        2 => Hold::Another,
                        _ => return Err(DecodeError::BadValue { field: "hold" }),
                    },
                    origin: read_u64(&mut r, "origin")?,
                });
            }
            Talk::Screens(cards)
        }
        tag::CLAIM => Talk::Claim { screen: ScreenId(r.u32("screen")?) },
        tag::CLAIMED => Talk::Claimed { screen: ScreenId(r.u32("screen")?), granted: r.flag("granted")? },
        tag::RELEASE => Talk::Release { screen: ScreenId(r.u32("screen")?) },
        tag::TAKEN_BACK => Talk::TakenBack { screen: ScreenId(r.u32("screen")?) },
        tag::SHOW => {
            let screen = ScreenId(r.u32("screen")?);
            let file = read_path(&mut r)?;
            if file.is_empty() {
                return Err(DecodeError::BadValue { field: "file" });
            }
            Talk::Show { screen, file, page: read_page(&mut r)? }
        }
        tag::OFFER => {
            Talk::Offer { gift: r.u32("gift")?, name: r.string("gift name", MAX_GIFT_NAME_BYTES)?, size: r.u32("gift size")?, hash: read_number(&mut r)? }
        }
        tag::WANT => Talk::Want { gift: r.u32("gift")?, from: r.u32("from")? },
        tag::PART => {
            let (gift, from) = (r.u32("gift")?, r.u32("from")?);
            let len = r.count("part", GIFT_PART_BYTES)?;
            Talk::Part { gift, from, bytes: r.take(len, "part")?.to_vec() }
        }
        tag::GOT => Talk::Got { gift: r.u32("gift")? },
        tag::NO_GIFT => Talk::NoGift { gift: r.u32("gift")? },
        other => return Err(DecodeError::UnknownTag(other)),
    };
    r.end()?;
    Ok(talk)
}

#[cfg(test)]
#[path = "session_wire_test.rs"]
mod session_wire_test;

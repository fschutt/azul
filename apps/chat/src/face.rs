//! The person's own picture: small, kept beside the conversations, and told to each conversation as a record of its own, so that the
//! others see it without a server that hands pictures out.

use std::path::{Path, PathBuf};

use azul_appkit::l10n::{t_args, Arg};
use azul_chat_core::space::SpaceState;
use azul_pim::data_uri::{decode_base64, encode_base64};
use azul_room_core::entry::{Entry, MAX_FACE_BYTES};

use crate::{pictures, ui::ChatApp};

/// The biggest file that is read for a picture.
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
/// A newcomer is told this device's picture in conversations of at most so many people.
pub(crate) const MAX_TOLD: usize = 60;

fn place(s: &ChatApp) -> PathBuf {
    s.data_root.join("chat").join("face.jpg")
}

/// The file at `path` as a picture of a person; none when it is none.
pub(crate) fn read(path: &Path) -> Option<Vec<u8>> {
    let size = std::fs::metadata(path).ok()?.len();
    if size > MAX_FILE_BYTES {
        return None;
    }
    pictures::make_face(&std::fs::read(path).ok()?).filter(|jpeg| jpeg.len() <= MAX_FACE_BYTES)
}

/// The picture kept on this device is read (at the start, with the conversations).
pub(crate) fn load(s: &mut ChatApp) {
    let kept = std::fs::read(place(s)).ok().filter(|b| b.len() <= MAX_FACE_BYTES && pictures::size_of(b).is_some());
    s.own_face = kept.map(|b| encode_base64(&b));
}

/// The person's picture is `face` from now on (none: the initials again); it is kept, and every conversation is told.
pub(crate) fn set(s: &mut ChatApp, face: Option<Vec<u8>>) {
    if !s.sample {
        let path = place(s);
        let done = match &face {
            Some(bytes) => path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, bytes)),
            None => match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
        };
        if let Err(e) = done {
            s.notice = t_args("azchat-store-failed", &[("why", Arg::from(e.to_string()))]);
        }
    }
    s.own_face = face.map(|b| encode_base64(&b));
    if s.own_face.is_none() {
        s.pictures.forget_face(&s.me);
    }
    let rooms: Vec<String> = s.index.spaces.iter().map(|sp| sp.id.clone()).collect();
    for room in rooms {
        say(s, &room);
    }
}

/// Tells conversation `room` this device's picture, when it has one.
pub(crate) fn tell(s: &mut ChatApp, room: &str) {
    if s.own_face.is_some() {
        say(s, room);
    }
}

/// A request that was not accepted, or a blocked conversation, is told nothing: the picture would say that somebody is here.
fn say(s: &mut ChatApp, room: &str) {
    if s.index.find(room).is_none_or(|sp| sp.state != SpaceState::Active) {
        return;
    }
    let entry = match &s.own_face {
        Some(data) => {
            let size = decode_base64(data).map_or(0, |b| b.len() as u64);
            Entry::face(data.clone(), size, 0)
        }
        None => Entry::no_face(0),
    };
    s.write_in(room, entry);
}

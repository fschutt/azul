use std::fs;

use azlin_drop::Seeded;
use azlin_regbase::{verify_sender, LeaderTime, Sent, SignatureSet};
use azlin_requests::{Folder, Mail, PIECE_MOST};
use azlin_wire::{head::Header, values::Setting, verbs::RequestUpload};

use super::{pieces, sender, NoSender, SENDER_FILE};
use crate::{spool::Spool, test_storage::Storage, testdir::TestDir};

fn mail() -> Mail {
    Mail::new(LeaderTime::from_secs(5), Folder::Inbox, &["$seen".to_string()], Some("anna@example.org"))
}

#[test]
fn a_mail_is_cut_into_pieces_that_a_device_joins_again() {
    let dir = TestDir::new("letter");
    let storage = Storage::new(1);
    let random = &mut Seeded::new(b"letter");
    let key = sender(&dir.join("state"), random).unwrap();
    let to = &storage.dropped;
    for (length, count) in [(0, 1), (1, 1), (PIECE_MOST, 1), (PIECE_MOST + 1, 2), (2 * PIECE_MOST + 7, 3)] {
        let message: Vec<u8> = (0..length).map(|n| (n % 251) as u8).collect();
        let sealed = pieces(&to.place, &to.key, &key, mail(), &message, random).unwrap();
        assert_eq!(sealed.len(), count, "{length} bytes");
        let spool = Spool::open_or_make(&dir.join(&format!("spool-{length}"))).unwrap();
        let mut names = Vec::new();
        for piece in &sealed {
            names.push(piece.drop.to_string());
            spool.write_sealed(&piece.drop.to_string(), &piece.ask, &piece.sealed).unwrap();
            storage.take_in(&spool, &piece.drop.to_string(), key.public(), &[1, 2]);
        }
        let (read, text) = storage.read_mail(&spool, &names, &names[0]);
        assert_eq!((read, text == message), (mail(), true), "{length} bytes");
    }
}

/// The request takes the files of one sender. Somebody who changes a piece on its way, or sends one of his own, has no
/// signature for it.
#[test]
fn a_letter_without_the_signature_of_its_sender_is_not_mail() {
    let dir = TestDir::new("letter-signed");
    let to = Storage::new(1).dropped;
    let random = &mut Seeded::new(b"letter");
    let key = sender(&dir.join("state"), random).unwrap();
    let other = sender(&dir.join("other"), random).unwrap();
    let piece = pieces(&to.place, &to.key, &key, mail(), b"text", random).unwrap().remove(0);
    let ask = RequestUpload::decode(&piece.ask).unwrap();
    let Setting::Is(signatures) = &ask.sender else {
        panic!("not signed");
    };
    let signatures = SignatureSet::from_bytes(signatures.as_bytes()).unwrap();
    let sent = Sent {
        request: ask.request,
        drop: ask.drop,
        length: ask.length.get(),
        hash: ask.hash,
    };
    assert!(verify_sender(&sent, key.public(), &signatures).is_ok());
    assert!(verify_sender(&sent, other.public(), &signatures).is_err(), "the key of another server");
    let mut changed = sent;
    changed.length += 1;
    assert!(verify_sender(&changed, key.public(), &signatures).is_err(), "another length");
    let mut changed = sent;
    changed.request = Storage::new(2).dropped.place.request;
    assert!(verify_sender(&changed, key.public(), &signatures).is_err(), "another request");
}

#[test]
fn the_key_is_made_once_and_one_that_cannot_be_read_is_not_made_anew() {
    let dir = TestDir::new("sender");
    let state = dir.join("state");
    let first = sender(&state, &mut Seeded::new(b"one")).unwrap();
    let again = sender(&state, &mut Seeded::new(b"two")).unwrap();
    assert_eq!(first.public(), again.public());
    assert_eq!(fs::read_dir(&state).unwrap().count(), 1, "no file under a random name stays");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(state.join(SENDER_FILE)).unwrap().permissions().mode() & 0o777, 0o600);
    }
    fs::write(state.join(SENDER_FILE), b"cut").unwrap();
    assert_eq!(sender(&state, &mut Seeded::new(b"three")).err(), Some(NoSender::Unreadable));
    assert_eq!(fs::read(state.join(SENDER_FILE)).unwrap(), b"cut");
}

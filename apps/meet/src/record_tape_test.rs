use std::{fs, path::PathBuf};

use super::*;

/// A file in a folder of its own, which goes with the test.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("azmeet-tape-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("a folder");
        Place(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("1.wav")
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.0));
    }
}

/// The samples of a file, and that its header fits.
fn sound(path: &std::path::Path) -> Vec<i16> {
    let bytes = fs::read(path).expect("the file");
    let said = u32::from_le_bytes(bytes[40..44].try_into().unwrap()) as usize;
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize, said + 36);
    assert!(bytes.len() >= 44 + said, "the header names no more than there is");
    bytes[44..44 + said].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
}

const BEN: u64 = 7;
const CLEO: u64 = 9;

/// Nothing to do after a second.
fn quiet() -> impl FnMut() {
    || {}
}

#[test]
fn only_the_voices_that_agreed_are_on_the_tape_from_a_moment_after_the_yes() {
    let (mut tape, turns) = Tape::new();
    let ben = vec![1_000i16; TURN];
    let play = |tape: &mut Tape, turns: usize| {
        for _ in 0..turns {
            assert!(tape.turn([(BEN, RATE, ben.as_slice())]));
        }
    };
    play(&mut tape, 5);
    assert!(!tape.has_sound(), "nobody agreed yet");
    tape.set_voices(&BTreeSet::from([BEN]), LeftOut::Nobody);
    // 50 turns are a second after the yes, and 49 the rest of the hush after his own last word before it
    play(&mut tape, 105);
    assert!(tape.has_sound());
    tape.set_voices(&BTreeSet::new(), LeftOut::Somebody);
    play(&mut tape, 5);
    drop(tape);
    let place = Place::new("voices");
    assert_eq!(write(&place.file(), &turns, &mut quiet()).expect("written"), End::Stopped);
    let heard = sound(&place.file());
    assert_eq!(heard.len(), TURN * 115);
    assert!(heard[..TURN * 104].iter().all(|v| *v == 0), "before the yes, and what the call still had to play then");
    assert!(heard[TURN * 104..TURN * 110].iter().all(|v| (i32::from(*v) - 1_000).abs() < 3), "Ben: {}", heard[TURN * 104]);
    assert!(heard[TURN * 110..].iter().all(|v| *v == 0), "taken back: at once");
}

/// A loudspeaker that opens slowly blocks the call for two seconds: what it still had to play comes after them.
#[test]
fn a_wait_goes_on_after_a_gap_of_the_call() {
    let ben = vec![1_000i16; TURN];
    let empty = |tape: &mut Tape, turns: usize| (0..turns).all(|_| tape.turn([]));
    let first_sound = |mut tape: Tape| {
        tape.skip(100);
        (0..100).find(|_| {
            assert!(tape.turn([(BEN, RATE, ben.as_slice())]));
            tape.has_sound()
        })
    };
    let (mut tape, _turns) = Tape::new();
    tape.set_voices(&BTreeSet::from([BEN]), LeftOut::Nobody);
    assert!(empty(&mut tape, 10));
    assert_eq!(first_sound(tape), Some(89), "the 40 turns that were left of the second after his yes, and the hush after his last word in it");

    let after_a_while = |before: LeftOut, then: LeftOut, turns: usize| {
        let (mut tape, _turns) = Tape::new();
        tape.set_voices(&BTreeSet::from([BEN]), before);
        assert!(empty(&mut tape, 60));
        tape.set_voices(&BTreeSet::from([BEN]), then);
        assert!(empty(&mut tape, turns));
        first_sound(tape)
    };
    let hush = Some(HUSH as usize);
    assert_eq!(after_a_while(LeftOut::Nobody, LeftOut::Nobody, 0), Some(0), "everybody agreed long ago");
    assert_eq!(after_a_while(LeftOut::Somebody, LeftOut::Somebody, 0), hush, "Cleo can have spoken in the gap, and is in his microphone");
    assert_eq!(after_a_while(LeftOut::Somebody, LeftOut::Nobody, 0), hush, "also when she left before its end");
    assert_eq!(after_a_while(LeftOut::Somebody, LeftOut::Nobody, 60), Some(0), "she left before it");
}

#[test]
fn nobody_is_on_the_tape_while_one_that_did_not_agree_sounds() {
    let (mut tape, turns) = Tape::new();
    let mine = vec![0.25; TURN];
    let (ben, cleo) = (vec![1_000i16; TURN], vec![9_000i16; TURN]);
    tape.set_voices(&BTreeSet::from([BEN]), LeftOut::Somebody);
    // the second after Ben's yes
    for _ in 0..50 {
        assert!(tape.turn([]));
    }
    tape.push_mine(RATE, &vec![0.25; TURN * 3]);
    assert!(tape.turn([(BEN, RATE, ben.as_slice())]));
    // Ben comes first in this turn, and has a rest of Cleo in his microphone
    assert!(tape.turn([(BEN, RATE, ben.as_slice()), (CLEO, RATE, cleo.as_slice())]));
    for _ in 0..HUSH {
        tape.push_mine(RATE, &mine);
        assert!(tape.turn([(BEN, RATE, ben.as_slice())]));
    }
    assert_eq!(tape.left_out_ms(), HUSH * TURN_MS);
    assert_eq!((tape.unheard_ms(CLEO), tape.unheard_ms(BEN)), (TURN_MS, 0), "whose voice it was");
    drop(tape);
    let place = Place::new("mine");
    assert_eq!(write(&place.file(), &turns, &mut quiet()).expect("written"), End::Stopped);
    let heard = sound(&place.file());
    assert_eq!(heard.len(), TURN * 102);
    let both = |part: &[i16]| part.iter().all(|v| (i32::from(*v) - 9_191).abs() < 4);
    assert!(both(&heard[TURN * 50..TURN * 51]), "{}", heard[TURN * 50]);
    assert!(heard[TURN * 51..TURN * 101].iter().all(|v| *v == 0), "a loudspeaker gives Cleo to every microphone");
    assert!(both(&heard[TURN * 101..]), "{}", heard[TURN * 101]);
}

#[test]
fn a_disk_that_is_too_slow_costs_turns_and_moves_nothing() {
    let (mut tape, turns) = Tape::new();
    tape.set_voices(&BTreeSet::from([BEN]), LeftOut::Somebody);
    let loud = vec![5_000i16; TURN];
    for _ in 0..WAITING + 3 {
        assert!(tape.turn([(BEN, RATE, loud.as_slice())]), "it never waits");
    }
    assert_eq!(tape.lost_ms(), 60);
    let first = turns.recv().expect("a turn");
    assert!(tape.turn([(BEN, RATE, loud.as_slice())]));
    drop(tape);
    let (out, all) = sync_channel(WAITING + 1);
    out.send(first).unwrap();
    for turn in turns {
        out.send(turn).unwrap();
    }
    drop(out);
    let place = Place::new("slow");
    assert_eq!(write(&place.file(), &all, &mut quiet()).expect("written"), End::Stopped);
    let heard = sound(&place.file());
    assert_eq!(heard.len(), TURN * (WAITING + 4), "the lost turns are silence at their place");
    assert!(heard[TURN * WAITING..TURN * (WAITING + 3)].iter().all(|v| *v == 0));
    assert!(heard[TURN * (WAITING + 3)..].iter().all(|v| *v > 4_900));
}

#[test]
fn a_program_that_is_killed_leaves_a_file_that_plays_and_an_older_file_is_never_written_over() {
    let place = Place::new("killed");
    let (out, turns) = sync_channel(200);
    for at in 0..120 {
        out.send((at, vec![100; TURN])).unwrap();
    }
    // the header after 100 turns, and 20 turns behind it that it does not know of
    let mut file = File::options().read(true).write(true).create_new(true).open(place.file()).unwrap();
    file.write_all(&header(0)).unwrap();
    drop(out);
    let (mut written, mut seconds) = (0, 0);
    assert_eq!(write_turns(&mut file, &turns, &mut written, &mut || seconds += 1).unwrap(), End::Stopped);
    assert_eq!((written, seconds), (120, 2));
    drop(file);
    assert_eq!(sound(&place.file()).len(), TURN * 100);
    let (_tape, none) = Tape::new();
    assert_eq!(write(&place.file(), &none, &mut quiet()).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(sound(&place.file()).len(), TURN * 100);
}

#[test]
fn the_tape_says_when_its_writer_is_gone_and_another_rate_keeps_its_length() {
    let (mut tape, turns) = Tape::new();
    drop(turns);
    assert!(!tape.turn([]));
    assert_eq!(at_rate(16_000, &[0.5; 320], TURN).len(), TURN);
    assert_eq!(at_rate(44_100, &[0.5; 882], TURN).len(), TURN);
    assert!(at_rate(16_000, &[0.5; 320], TURN).iter().all(|v| (*v - 0.5).abs() < 1e-6));
    assert!(at_rate(1, &[0.5; 320], TURN).is_empty(), "no voice has this rate");
}

/// The pieces of a WAV file behind its first twelve bytes, by name.
fn pieces(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    let mut at = 12;
    while at < bytes.len() {
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        found.push((String::from_utf8(bytes[at..at + 4].to_vec()).unwrap(), bytes[at + 8..at + 8 + size].to_vec()));
        at += 8 + size + size % 2;
    }
    assert_eq!(at, bytes.len());
    found
}

#[test]
fn the_file_says_itself_who_is_not_in_it_and_plays_as_before() {
    for note in ["Nicht aufgenommen: Jörg (12 s).", "Not recorded: Ben (12 s)."] {
        let (mut tape, turns) = Tape::new();
        for _ in 0..3 {
            assert!(tape.turn([]));
        }
        drop(tape);
        let place = Place::new("note");
        assert_eq!(write(&place.file(), &turns, &mut quiet()).expect("written"), End::Stopped);
        let before = fs::read(place.file()).expect("the file");
        add_note(&place.file(), note).expect("noted");
        let bytes = fs::read(place.file()).expect("the file");
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize, bytes.len() - 8);
        assert_eq!(&bytes[8..before.len()], &before[8..], "the sound is not touched");
        let pieces = pieces(&bytes);
        assert_eq!(pieces.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["fmt ", "data", "LIST"]);
        let list = &pieces[2].1;
        assert_eq!(&list[..8], b"INFOICMT");
        let said = u32::from_le_bytes(list[8..12].try_into().unwrap()) as usize;
        assert_eq!((said, &list[12..12 + said - 1], list[12 + said - 1]), (note.len() + 1, note.as_bytes(), 0));
    }
}

/// The program was killed after `turns` turns, of which the header names the first `named`.
fn killed(path: &std::path::Path, turns: u64, named: u64) {
    let turn = TURN as u64 * 2;
    let mut bytes = header((named * turn) as u32).to_vec();
    bytes.extend((0..turns * turn).map(|i| (i % 200) as u8));
    // the turn that was being written
    bytes.extend_from_slice(&[7; 11]);
    fs::write(path, bytes).expect("a file");
}

#[test]
fn a_recording_of_a_killed_program_keeps_its_last_second_and_gets_its_note() {
    let place = Place::new("last-second");
    killed(&place.file(), 70, 50);
    let note = "Not recorded: Ben (12 s).";
    assert_eq!(finish(&place.file(), note).expect("ended"), 70 * TURN_MS);
    let bytes = fs::read(place.file()).expect("the file");
    let parts = pieces(&bytes);
    assert_eq!(parts.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["fmt ", "data", "LIST"]);
    assert_eq!(parts[1].1.len(), 70 * TURN * 2);
    assert!(String::from_utf8_lossy(&parts[2].1).contains(note));
    // once more, after the file beside it could not be written: one note, and the note is no sound
    assert_eq!(finish(&place.file(), note).expect("ended"), 70 * TURN_MS);
    assert_eq!(fs::read(place.file()).expect("the file"), bytes);
}

/// The computer went off between the note and the length of the file.
#[test]
fn a_note_that_was_cut_in_the_middle_does_not_become_sound() {
    let place = Place::new("cut-note");
    killed(&place.file(), 5, 5);
    let mut bytes = fs::read(place.file()).expect("the file");
    bytes.truncate(HEADER as usize + 5 * TURN * 2);
    bytes.extend_from_slice(b"LIST\x20\0\0\0INFO");
    bytes.resize(bytes.len() + TURN * 2, 0);
    fs::write(place.file(), bytes).expect("a file");
    assert_eq!(finish(&place.file(), "Not recorded: Ben.").expect("ended"), 5 * TURN_MS);
    let parts = pieces(&fs::read(place.file()).expect("the file"));
    assert_eq!((parts.len(), parts[1].1.len()), (3, 5 * TURN * 2));
}

#[test]
fn a_file_that_is_no_recording_of_this_program_is_not_changed() {
    let place = Place::new("foreign");
    let song = [&b"RIFF\x24\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0"[..], &[3; 60]].concat();
    fs::write(place.file(), &song).expect("a file");
    assert!(finish(&place.file(), "Not recorded: Ben.").is_err());
    assert_eq!(fs::read(place.file()).expect("the file"), song);
}

#[test]
fn what_the_disk_says_is_an_end_of_its_own() {
    let end = |kind: io::ErrorKind| End::from(io::Error::from(kind));
    assert_eq!(end(io::ErrorKind::StorageFull), End::DiskFull);
    assert_eq!(end(io::ErrorKind::PermissionDenied), End::NotAllowed);
    assert_eq!(End::from(io::Error::other("the cable")), End::Failed(String::from("the cable")));
}

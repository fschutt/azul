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
    let (ben, cleo) = (vec![1_000i16; TURN], vec![9_000i16; TURN]);
    let play = |tape: &mut Tape, turns: usize| {
        for _ in 0..turns {
            assert!(tape.turn([(BEN, RATE, ben.as_slice()), (CLEO, RATE, cleo.as_slice())]));
        }
    };
    play(&mut tape, 5);
    assert!(!tape.has_sound(), "nobody agreed yet");
    tape.set_voices(&BTreeSet::from([BEN]));
    play(&mut tape, 15);
    assert!(tape.has_sound());
    tape.set_voices(&BTreeSet::new());
    play(&mut tape, 5);
    drop(tape);
    let place = Place::new("voices");
    assert_eq!(write(&place.file(), &turns, &mut quiet()).expect("written"), End::Stopped);
    let heard = sound(&place.file());
    assert_eq!(heard.len(), TURN * 25);
    assert!(heard[..TURN * 15].iter().all(|v| *v == 0), "before the yes, and what the call still had to play then");
    assert!(heard[TURN * 15..TURN * 20].iter().all(|v| (i32::from(*v) - 1_000).abs() < 3), "Ben alone: {}", heard[TURN * 15]);
    assert!(heard[TURN * 20..].iter().all(|v| *v == 0), "taken back: at once");
}

#[test]
fn ones_own_voice_is_left_out_while_one_that_did_not_agree_sounds() {
    let (mut tape, turns) = Tape::new();
    let mine = vec![0.25; TURN];
    let cleo = vec![9_000i16; TURN];
    tape.push_mine(RATE, &vec![0.25; TURN * 3]);
    assert!(tape.turn([]));
    assert!(tape.turn([(CLEO, RATE, cleo.as_slice())]));
    for _ in 2..=21 {
        tape.push_mine(RATE, &mine);
        assert!(tape.turn([]));
    }
    assert_eq!(tape.left_out_ms(), 20 * TURN_MS);
    drop(tape);
    let place = Place::new("mine");
    assert_eq!(write(&place.file(), &turns, &mut quiet()).expect("written"), End::Stopped);
    let heard = sound(&place.file());
    assert_eq!(heard.len(), TURN * 22);
    assert!(heard[..TURN].iter().all(|v| (i32::from(*v) - 8_191).abs() < 3));
    assert!(heard[TURN..TURN * 21].iter().all(|v| *v == 0), "the loudspeaker gives Cleo to this microphone");
    assert!(heard[TURN * 21..].iter().all(|v| (i32::from(*v) - 8_191).abs() < 3));
}

#[test]
fn a_disk_that_is_too_slow_costs_turns_and_moves_nothing() {
    let (mut tape, turns) = Tape::new();
    tape.set_voices(&BTreeSet::from([BEN]));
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

#[test]
fn what_the_disk_says_is_an_end_of_its_own() {
    let end = |kind: io::ErrorKind| End::from(io::Error::from(kind));
    assert_eq!(end(io::ErrorKind::StorageFull), End::DiskFull);
    assert_eq!(end(io::ErrorKind::PermissionDenied), End::NotAllowed);
    assert_eq!(End::from(io::Error::other("the cable")), End::Failed(String::from("the cable")));
}

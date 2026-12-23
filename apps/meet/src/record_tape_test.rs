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

#[test]
fn only_the_voices_that_agreed_and_ones_own_are_on_the_tape() {
    let (mut tape, turns) = Tape::new();
    let (ben, cleo) = (vec![1_000i16; TURN], vec![9_000i16; TURN]);
    let play = |tape: &mut Tape| tape.turn([(BEN, RATE, ben.as_slice()), (CLEO, RATE, cleo.as_slice())]);
    assert!(play(&mut tape));
    tape.set_voices(BTreeSet::from([BEN]));
    tape.push_mine(RATE, &vec![0.25; TURN]);
    assert!(play(&mut tape));
    tape.set_voices(BTreeSet::new());
    assert!(play(&mut tape));
    drop(tape);
    let place = Place::new("voices");
    assert_eq!(write(&place.file(), &turns).expect("written"), 60);
    let heard = sound(&place.file());
    assert_eq!(heard.len(), TURN * 3);
    assert!(heard[..TURN].iter().all(|v| *v == 0), "nobody agreed yet");
    assert!(heard[TURN..TURN * 2].iter().all(|v| (i32::from(*v) - 9_191).abs() < 3), "Ben and this side: {}", heard[TURN]);
    assert!(heard[TURN * 2..].iter().all(|v| *v == 0), "Ben took it back");
}

#[test]
fn a_disk_that_is_too_slow_costs_turns_and_moves_nothing() {
    let (mut tape, turns) = Tape::new();
    tape.set_voices(BTreeSet::from([BEN]));
    let loud = vec![5_000i16; TURN];
    for _ in 0..WAITING + 3 {
        assert!(tape.turn([(BEN, RATE, loud.as_slice())]), "it never waits");
    }
    assert_eq!(tape.lost(), 3);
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
    write(&place.file(), &all).expect("written");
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
    write_turns(&mut file, &turns).unwrap();
    drop(file);
    assert_eq!(sound(&place.file()).len(), TURN * 100);
    let (_tape, none) = Tape::new();
    assert_eq!(write(&place.file(), &none).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(sound(&place.file()).len(), TURN * 100);
}

#[test]
fn the_tape_says_when_its_writer_is_gone_and_another_rate_keeps_its_length() {
    let (mut tape, turns) = Tape::new();
    drop(turns);
    assert!(!tape.turn([]));
    assert_eq!(at_rate(16_000, &[0.5; 320]).len(), TURN);
    assert_eq!(at_rate(44_100, &[0.5; 882]).len(), TURN);
    assert!(at_rate(16_000, &[0.5; 320]).iter().all(|v| (*v - 0.5).abs() < 1e-6));
}

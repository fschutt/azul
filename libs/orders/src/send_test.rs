//! The app and the program together: the way between them is a function call.

use azul_crypto::rng::OsRng;

use super::*;
use crate::{
    testing::{keys, HOSTILE},
    testkit::{wire, Line, Toy, ToyDone, Wire},
    ClaimNo, Claimed,
};

fn claimed(wire: &Wire, keys: &SigningKeys) -> Known {
    match bring::<Toy, _>(wire, Login::Root, b"program", "Anna".into(), PublicKey::of(&keys.verify_keys())) {
        Brought::Claim(Ended::Done(claimed)) => Known { server: claimed.server(), last: Number::NONE, changed: Number::NONE },
        other => panic!("{other:?}"),
    }
}

fn name(name: &str) -> Toy {
    Toy::Name { name: name.to_string() }
}

fn named(name: &str) -> Sent<ToyDone, crate::testkit::ToyNo, ()> {
    Sent::Ended(Ended::Done(ToyDone::Named(name.to_string())))
}

#[test]
fn the_name_of_a_program_is_one_plain_word_for_a_shell() {
    assert!(is_plain_name("azlin-root") && is_plain_name("door2"));
    for name in ["", "a b", "a;b", "$(a)", "a/b", "a'b", "ä"] {
        assert!(!is_plain_name(name), "{name:?}");
    }
}

#[test]
fn a_new_machine_gets_the_program_and_an_owner_and_no_value_is_in_a_command() {
    let (wire, keys) = (wire("send-all"), keys());
    let mut known = claimed(&wire, &keys);
    let sender = Sender { way: &wire, login: Login::Root, keys: &keys, name: "Anna" };
    for text in HOSTILE {
        assert_eq!(sender.own(&mut known, name(text), &[], &mut OsRng), named(text));
    }
    let mut commands = wire.commands.borrow().clone();
    commands.dedup();
    assert_eq!(
        commands,
        [
            "sh -c 'umask 077 && mkdir -p /var/lib/toy && rm -f /var/lib/toy/copied && set -C && cat > /var/lib/toy/copied && chmod 700 /var/lib/toy/copied'",
            "/var/lib/toy/copied claim",
            "/usr/local/bin/toy order",
        ]
    );
    assert_eq!(Command::order::<Toy>(Login::of("ubuntu")).text(), "sudo -n /usr/local/bin/toy order");
    assert_eq!(Command::is_there::<Toy>().text(), "test -x /usr/local/bin/toy && echo there || echo missing");
}

/// The one command with a shell in it, run by a shell. `/var/lib` is a folder of the test here.
#[test]
fn the_copy_is_a_new_file_for_root_alone_also_after_one_that_broke_off() {
    use std::{fs, io::Write as _, os::unix::fs::PermissionsExt as _, process::{self, Stdio}};

    let room = azul_testroom::Room::new("send-copy");
    let top = room.path().display().to_string();
    let text = Command::place::<Toy>(Login::Root).text().replace("/var/lib", &top);
    let run = |input: &[u8]| {
        let mut shell = process::Command::new("sh").args(["-c", &text]).stdin(Stdio::piped()).spawn().unwrap();
        shell.stdin.take().unwrap().write_all(input).unwrap();
        assert!(shell.wait().unwrap().success());
    };
    let mode = |path: &str| fs::symlink_metadata(room.join(path)).unwrap().permissions().mode() & 0o777;
    fs::write(room.join("victim"), "kept").unwrap();
    run(b"half");
    assert_eq!((mode("toy"), mode("toy/copied")), (0o700, 0o700));
    fs::remove_file(room.join("toy/copied")).unwrap();
    std::os::unix::fs::symlink(room.join("victim"), room.join("toy/copied")).unwrap();
    run(b"the program");
    assert!(fs::symlink_metadata(room.join("toy/copied")).unwrap().is_file());
    assert_eq!(fs::read(room.join("toy/copied")).unwrap(), b"the program");
    assert_eq!(fs::read(room.join("victim")).unwrap(), b"kept", "nothing is written through a link");
}

/// The question for the program, asked by a shell. `/usr/local/bin` is a folder of the test here.
#[test]
fn a_shell_says_whether_the_program_is_there() {
    use std::{fs, os::unix::fs::PermissionsExt as _, process};

    let room = azul_testroom::Room::new("send-look");
    let text = Command::is_there::<Toy>().text().replace("/usr/local/bin", &room.path().display().to_string());
    let says = || {
        let run = process::Command::new("sh").args(["-c", &text]).output().unwrap();
        assert!(run.status.success());
        last_line(&run.stdout).unwrap()
    };
    assert_eq!(says(), "missing");
    fs::write(room.join("toy"), "the program").unwrap();
    fs::set_permissions(room.join("toy"), fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(says(), "missing", "it cannot be started");
    fs::set_permissions(room.join("toy"), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(says(), "there");
}

#[test]
fn a_text_of_the_app_stands_between_two_quotes_and_nothing_in_it_ends_them() {
    static ECHO: Command = Command::fixed("IFS= read -r one; printf %s \"$one\"");
    assert_eq!((ECHO.door(), ECHO.text().as_str()), (Door::Fixed("IFS= read -r one; printf %s \"$one\""), "sh -c 'IFS= read -r one; printf %s \"$one\"'"));
    for text in ["", "a'b", "a\nb", "!!", "a\0b"] {
        assert!(std::panic::catch_unwind(|| Command::fixed(text)).is_err(), "{text:?}");
    }
}

#[test]
fn a_machine_says_what_it_is() {
    struct Says(&'static str, i32);
    impl Way for Says {
        type Error = ();
        fn start(&self, command: Command, _input: Input<'_>) -> Reached<()> {
            assert_eq!(command.text(), "uname -sm");
            Reached::Ran { code: self.1, printed: self.0.as_bytes().to_vec() }
        }
    }
    assert_eq!(machine::<Toy, _>(&wire("send-machine")), MachineIs::Linux(Processor::X86_64));
    for (says, code, is) in [
        ("Linux aarch64\n\n", 0, MachineIs::Linux(Processor::Aarch64)),
        ("Linux armv7l\n", 0, MachineIs::Other),
        ("FreeBSD amd64\n", 0, MachineIs::Other),
        ("", 0, MachineIs::NotKnown),
        ("Linux x86_64\n", 127, MachineIs::NotKnown),
    ] {
        assert_eq!(machine::<Toy, _>(&Says(says, code)), is, "{says}");
    }
}

#[test]
fn two_computers_with_one_key_take_turns() {
    let (wire, keys) = (wire("send-two"), keys());
    let mut one = claimed(&wire, &keys);
    let mut two = one;
    let sender = Sender { way: &wire, login: Login::Root, keys: &keys, name: "Anna" };
    for _ in 0..3 {
        assert_eq!(sender.own(&mut one, name("one"), &[], &mut OsRng), named("one"));
    }
    assert_eq!(sender.own(&mut two, name("two"), &[], &mut OsRng), named("two"));
    assert_eq!(two.last, Number::new(4));
    assert_eq!(sender.own(&mut one, name("one"), &[], &mut OsRng), named("one"));
}

#[test]
fn a_file_is_read_while_it_is_sent_and_goes_again_when_the_order_does() {
    let (wire, keys) = (wire("send-file"), keys());
    let mut one = claimed(&wire, &keys);
    let mut two = one;
    let sender = Sender { way: &wire, login: Login::Root, keys: &keys, name: "Anna" };
    let room = azul_testroom::Room::new("send-file-app");
    std::fs::write(room.join("image"), b"the package").unwrap();
    let file = File::open(room.join("image")).unwrap();
    let package = || Toy::Package { sha384: Digest::of(b"the package"), bytes: 11 };
    let has = Sent::Ended(Ended::Done(ToyDone::Has(Digest::of(b"the package"))));
    assert_eq!(sender.own_with(&mut one, package(), &file, &mut OsRng), has);
    // its number is used up, so the order goes twice, and the file from its start both times
    assert_eq!(sender.own_with(&mut two, package(), &file, &mut OsRng), has);
    assert_eq!(two.last, Number::new(2));
    let mut sent = Vec::new();
    Input { first: Zeroizing::new(b"order ".to_vec()), file: Behind::File(&file) }.write_to(&mut sent).unwrap();
    assert_eq!(sent, b"order the package");
}

#[test]
fn an_answer_that_does_not_come_is_not_known_and_a_look_tells_it() {
    let (wire, keys) = (wire("send-lost"), keys());
    let mut known = claimed(&wire, &keys);
    let sender = Sender { way: &wire, login: Login::Root, keys: &keys, name: "Anna" };
    wire.line.set(Line::LosesTheAnswer);
    assert_eq!(sender.own(&mut known, name("a"), &[], &mut OsRng), Sent::Ended(Ended::NotKnown(Unsure::NoAnswer)));
    let of = known.last;
    wire.line.set(Line::Good);
    let Sent::Ended(Ended::Done(frame::Done::Looked(looked))) = sender.frame::<Toy>(&mut known, frame::Order::Look, &[], &mut OsRng) else { panic!() };
    let frame::LastOrder::Was(last) = looked.last else { panic!() };
    assert_eq!((last.number, last.came_to), (of, frame::CameTo::Done));

    wire.line.set(Line::Closed);
    assert_eq!(sender.own(&mut known, name("a"), &[], &mut OsRng), Sent::NotStarted(()));
}

#[test]
fn a_program_that_arrived_in_part_takes_no_owner() {
    let (wire, keys) = (wire("send-cut"), keys());
    let bring_it = || bring::<Toy, _>(&wire, Login::Root, b"program", "Anna".into(), PublicKey::of(&keys.verify_keys()));
    wire.line.set(Line::Cuts);
    let found = Digest::of(b"pro");
    assert_eq!(bring_it(), Brought::Claim(Ended::No(ClaimNo::OtherProgram { found })));
    wire.line.set(Line::Good);
    let Brought::Claim(Ended::Done(Claimed::New { server })) = bring_it() else { panic!() };
    let again = bring_it();
    assert_eq!(again, Brought::Claim(Ended::Done(Claimed::Already { server, program: Digest::of(b"program") })));
}

#[test]
fn the_highest_number_of_all_is_not_taken_from_a_machine() {
    struct Liar;
    impl Way for Liar {
        type Error = ();
        fn start(&self, _command: Command, _input: Input<'_>) -> Reached<()> {
            let last = Number::new(u64::MAX);
            Reached::Ran { code: 0, printed: crate::answer_line(&Ended::<(), ()>::Refused(Refusal::Used { last })).unwrap().into_bytes() }
        }
    }
    let keys = keys();
    let mut known = Known { server: ServerId([1; 32]), last: Number::NONE, changed: Number::NONE };
    let sender = Sender { way: &Liar, login: Login::Root, keys: &keys, name: "Anna" };
    assert_eq!(sender.own(&mut known, name("a"), &[], &mut OsRng), Sent::NoNumber);
    assert_eq!(known.last, Number::new(1), "and what the app keeps stays usable");
}

/// A server that lies about its last number once must not shut this computer out of the honest one for good.
#[test]
fn a_computer_that_counted_too_far_comes_back() {
    let (wire, keys) = (wire("send-far"), keys());
    let mut known = claimed(&wire, &keys);
    known.last = Number::new(u64::MAX - 5);
    let sender = Sender { way: &wire, login: Login::Root, keys: &keys, name: "Anna" };
    assert_eq!(sender.own(&mut known, name("a"), &[], &mut OsRng), named("a"));
    // not 1: orders from before the disk was set back would fit in between
    assert_eq!(known.last, Number::new(Number::AHEAD_MOST));
    assert_eq!(wire.bed.home.record().unwrap().number, known.last);
    assert_eq!(sender.own(&mut known, name("b"), &[], &mut OsRng), named("b"));
}

/// Both looked at the same list. The second one hears of the change before anything of it is lost.
#[test]
fn two_people_who_change_the_list_at_once_do_not_undo_each_other() {
    use crate::{testing::line, Entry, Role};

    let (wire, anna, clara, dora) = (wire("send-list"), keys(), keys(), keys());
    let mut known = claimed(&wire, &anna);
    let sender = Sender { way: &wire, login: Login::Root, keys: &anna, name: "Anna" };
    let was = wire.bed.home.access().unwrap().keys;
    let with = |name: &str, new: &SigningKeys| {
        let anna = Entry { name: "Anna".into(), role: Role::Owner, key: PublicKey::of(&anna.verify_keys()) };
        vec![crate::Line { entry: anna, proof: crate::Proof::WasThere }, line(known.server, name, Role::Admin, new)]
    };
    let (first, second) = (with("Clara", &clara), with("Dora", &dora));
    let mut other = known;
    assert_eq!(sender.set_keys::<Toy>(&mut known, &was, first, &mut OsRng), Sent::Ended(Ended::Done(frame::Done::KeysSet)));
    assert_eq!(sender.set_keys::<Toy>(&mut other, &was, second, &mut OsRng), Sent::Ended(Ended::No(frame::No::ListChanged)));
    let names: Vec<String> = wire.bed.home.access().unwrap().keys.entries().iter().map(|entry| entry.name.as_str().to_string()).collect();
    assert_eq!(names, ["Anna", "Clara"]);
}

//! Real programs that behave badly. Each test ends long before the program would.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use azlin_run_program::{
    process::{Ended, Process, Runs, What},
    variables::NotSet,
    window_thread, Cap, End, Env, Input, NotStarted, Output, Program, Ran, Rest, Run, Running, Stop, Stream, Time, Why, Zeroizing,
};
use azul_testroom::Room;

const LONG: Time = Time::AtMost(Duration::from_secs(60));
const SHORT: Time = Time::AtMost(Duration::from_millis(400));

fn program() -> Program {
    Program::File(PathBuf::from(env!("CARGO_BIN_EXE_run-program-child")))
}

fn child(words: &[&str], time: Time) -> Run {
    Run::new(program(), words, Env::Empty, time)
}

/// Runs it, and says how long that took.
fn timed(run: Run) -> (Ran, Duration) {
    let began = Instant::now();
    let ran = run.run().unwrap();
    (ran, began.elapsed())
}

/// The process whose number the child printed.
fn printed(ran: &Ran) -> u32 {
    ran.out.text().trim().parse().unwrap()
}

/// Whether the process with this number is gone, or goes within ten seconds.
fn goes(number: u32) -> bool {
    let until = Instant::now() + Duration::from_secs(10);
    while Instant::now() < until {
        match Process::of(number) {
            Err(_) => return true,
            Ok(process) if process.runs() == Runs::No => return true,
            Ok(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    false
}

/// An app keeps a program that runs beside it in a place that several threads look at.
#[test]
fn a_running_program_can_be_kept_in_a_shared_place() {
    fn is_shared<T: Send + Sync>() {}
    is_shared::<Running>();
}

#[test]
fn ten_megabytes_on_both_outputs_arrive() {
    let run = child(&["flood", "10"], LONG).out(Output::Kept(Cap::first(20 << 20))).err(Output::Kept(Cap::first(20 << 20)));
    let ran = run.run().unwrap();
    assert_eq!(ran.end, End::Code(0));
    for printed in [ran.out, ran.err] {
        assert_eq!((printed.bytes.len(), printed.rest), (10 << 20, Rest::Complete));
    }
}

#[test]
fn what_is_over_the_cap_is_counted_and_the_program_ends_by_itself() {
    let ran = child(&["flood", "10"], LONG).out(Output::Kept(Cap::first(1000))).err(Output::Kept(Cap::last(1000))).run().unwrap();
    assert_eq!(ran.end, End::Code(0));
    for printed in [&ran.out, &ran.err] {
        let dropped = Rest::Dropped((10 << 20) - 1000);
        assert_eq!((printed.bytes.len(), printed.rest), (1000, dropped));
        assert_eq!(printed.whole(), Err(dropped));
    }
}

#[test]
fn a_program_can_end_as_soon_as_it_is_over_the_cap() {
    let ran = child(&["say-and-wait"], LONG).out(Output::Kept(Cap::first(2).ends_over())).run().unwrap();
    assert_eq!((ran.end, ran.out.text().as_ref()), (End::TooMuch, "he"));
    // it ends by itself with the code 0, and the answer is cut all the same
    let quick = child(&["folder"], LONG).out(Output::Kept(Cap::first(1).ends_over())).run().unwrap();
    assert_eq!((quick.end, quick.out.bytes.len()), (End::TooMuch, 1));
}

#[test]
fn the_caller_reads_a_long_output_while_it_comes() {
    // far more than what waits for the reader, and the other output is full meanwhile
    let (count, ran) = child(&["flood", "10"], LONG).read_by(|out| std::io::copy(out, &mut std::io::sink())).unwrap();
    assert_eq!((count.unwrap(), ran.end, ran.out.bytes.len(), ran.err.bytes.len()), (10 << 20, End::Code(0), 0, 4 << 20));
    // the caller reads ten bytes and returns, while the program still prints
    let mut ten = [0u8; 10];
    let (said, ran) = child(&["say-and-wait"], LONG).read_by(|out| out.read_exact(&mut ten[..5]).map(|()| 5)).unwrap();
    assert_eq!((said.unwrap(), &ten[..5], ran.end), (5, &b"here\n"[..], End::Stopped));
    // the time is over while the caller waits for more
    let (said, ran) = child(&["say-and-wait"], SHORT).read_by(|out| std::io::read_to_string(out)).unwrap();
    assert_eq!((said.unwrap().trim(), ran.end), ("here", End::OverTime(Duration::from_millis(400))));
}

#[test]
fn input_and_output_go_at_the_same_time() {
    let bytes: Vec<u8> = (0..10_000_000u32).map(|n| n as u8).collect();
    let run = child(&["echo"], LONG).input(Input::Bytes(Zeroizing::new(bytes.clone()))).out(Output::Kept(Cap::first(20 << 20)));
    let ran = run.run().unwrap();
    assert_eq!((ran.end, ran.out.rest), (End::Code(7), Rest::Complete));
    assert!(ran.out.bytes == bytes);
}

#[test]
fn a_program_that_never_reads_its_input_holds_nobody_up() {
    let (ran, took) = timed(child(&["wait"], SHORT).input(Input::Bytes(Zeroizing::new(vec![0; 10 << 20]))));
    assert_eq!(ran.end, End::OverTime(Duration::from_millis(400)));
    assert!(took < Duration::from_secs(10), "{took:?}");
    // and one that ends without reading it is judged by its code
    assert_eq!(child(&["code", "3"], LONG).input(Input::Bytes(Zeroizing::new(vec![0; 10 << 20]))).run().unwrap().end, End::Code(3));
}

#[test]
fn a_child_that_it_leaves_behind_ends_with_it() {
    let (ran, took) = timed(child(&["leaves-a-child"], LONG));
    assert_eq!((ran.end, ran.out.rest), (End::Code(0), Rest::Complete));
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert!(goes(printed(&ran)));
}

#[test]
fn a_child_that_it_leaves_behind_may_stay() {
    // a hook of a backup starts a service and ends
    let (ran, took) = timed(child(&["leaves-a-child"], LONG).what_it_leaves_may_stay());
    assert!(matches!((ran.end, ran.out.rest), (End::Code(0), Rest::StillOpen { .. })));
    assert!(took < Duration::from_secs(10), "{took:?}");
    let service = Process::of(printed(&ran)).unwrap();
    assert_eq!(service.runs(), Runs::Yes);
    assert_eq!(service.end(What::TheProcess), Ended::Told);
    assert!(goes(printed(&ran)));
    // one that a limit ends takes its child with it
    let ran = child(&["waits-with-a-child"], Time::AtMost(Duration::from_secs(2))).what_it_leaves_may_stay().run().unwrap();
    assert_eq!(ran.end, End::OverTime(Duration::from_secs(2)));
    assert!(goes(printed(&ran)));
}

#[test]
fn the_caller_reads_an_output_by_itself() {
    use std::io::Read;
    let mut running = child(&["flood", "3"], LONG).out(Output::Read).start().unwrap();
    let mut bytes = Vec::new();
    running.output().take().unwrap().read_to_end(&mut bytes).unwrap();
    let ran = running.wait();
    assert_eq!((bytes.len(), ran.end, ran.out.bytes.len(), ran.err.bytes.len()), (3 << 20, End::Code(0), 0, 3 << 20));
}

#[test]
fn a_time_limit_ends_the_children_too() {
    let (ran, took) = timed(child(&["waits-with-a-child"], Time::AtMost(Duration::from_secs(2))));
    assert_eq!((ran.end, ran.out.rest), (End::OverTime(Duration::from_secs(2)), Rest::Complete));
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert!(goes(printed(&ran)));
}

#[test]
fn a_program_that_is_quiet_too_long_ends() {
    let quiet = Duration::from_millis(500);
    let ran = child(&["say-and-wait"], LONG).quiet(quiet).run().unwrap();
    assert_eq!((ran.end, ran.out.text().trim()), (End::Quiet(quiet), "here"));
}

#[test]
fn the_caller_can_stop_it() {
    let began = Instant::now();
    let ran = child(&["wait"], LONG).run_until(&|| if began.elapsed() > Duration::from_millis(200) { Stop::Now } else { Stop::GoOn }).unwrap();
    assert_eq!(ran.end, End::Stopped);
    assert!(began.elapsed() < Duration::from_secs(10));
}

#[test]
fn each_reason_for_no_start_has_its_own_word() {
    let why = |run: Run| run.run().unwrap_err().why;
    let there = Room::new("no-start");
    assert_eq!(why(Run::new(Program::on_path("no-such-program-4711"), ["x"], Env::Empty, LONG)), Why::NoSuchProgram);
    assert_eq!(why(Run::new(Program::File(there.join("no-such-program-4711")), ["x"], Env::Empty, LONG)), Why::NoSuchProgram);
    assert_eq!(why(Run::new(Program::File("bin/tool".into()), ["x"], Env::Empty, LONG)), Why::NotAbsolute);
    assert_eq!(why(child(&["code", "0"], LONG).folder(there.join("no-such-folder-4711"))), Why::NoFolder);
    let missing = Run::new(Program::on_path("no-such-program-4711"), ["x"], Env::Empty, LONG).run().unwrap_err();
    assert_eq!(missing.to_string(), "no-such-program-4711 is not on this machine");
}

#[test]
fn a_setting_names_a_file_or_a_program_of_the_path() {
    assert_eq!(Program::named("git"), Program::on_path("git"));
    let here = std::env::current_dir().unwrap();
    assert_eq!(Program::named(here.join("git").to_str().unwrap()), Program::file(here.join("git")));
    assert_eq!(Program::named("./git"), Program::file(here.join("git")));
    assert_eq!(Program::named("bin/git"), Program::file(here.join("bin").join("git")));
}

#[test]
fn a_file_that_is_no_program_of_this_machine_says_so() {
    let room = Room::new("other");
    let file = room.join(if cfg!(windows) { "other.exe" } else { "other" });
    std::fs::write(&file, b"\x7fELF, and then something else").unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let not = Run::new(Program::File(file.clone()), ["x"], Env::Empty, LONG).run().unwrap_err();
    assert_eq!(not, NotStarted { program: file.display().to_string(), why: Why::OtherMachine });
}

#[test]
fn variables_and_the_folder_arrive() {
    let variable = |run: Run| run.run().unwrap().out.text().trim().to_string();
    // cargo sets both of these for this test, as a CI job sets its token
    let asks = |name: &'static str, env: Env| Run::new(program(), ["variable", name], env, LONG);
    let named = || Env::ours(&[&["CARGO_PKG_NAME"]]);
    let whole = || Env::WholeOfThePerson { because: "a test" };
    assert_eq!(variable(asks("CARGO_PKG_NAME", Env::Empty)), "not set");
    assert_eq!(variable(asks("CARGO_PKG_NAME", Env::Empty).variable("CARGO_PKG_NAME", "x y")), "x y");
    assert_eq!(variable(asks("CARGO_PKG_NAME", named())), "azlin-run-program");
    assert_eq!(variable(asks("CARGO_PKG_NAME", named()).without("CARGO_PKG_NAME")), "not set");
    assert_eq!(variable(asks("CARGO_MANIFEST_DIR", named())), "not set");
    assert_eq!(variable(asks("CARGO_MANIFEST_DIR", whole())), env!("CARGO_MANIFEST_DIR"));
    assert_eq!(variable(asks("CARGO_MANIFEST_DIR", whole()).without("CARGO_MANIFEST_DIR")), "not set");
    assert_eq!(variable(asks("LC_ALL", whole()).plain_words()), "C");
    assert_eq!(asks("A", Env::Empty).variable("A=B", "x").run().unwrap_err().why, Why::Variable(NotSet::BadName));
    let room = Room::new("folder");
    let folder = room.canonicalize().unwrap();
    let there = PathBuf::from(variable(child(&["folder"], LONG).folder(&folder)));
    assert_eq!(there.canonicalize().unwrap(), folder);
}

#[test]
fn a_running_program_takes_input_and_is_heard_as_it_prints() {
    use std::io::Write;
    let heard = Arc::new(Mutex::new(Vec::new()));
    let ear = Arc::clone(&heard);
    let run = child(&["echo"], LONG).input(Input::Written).heard(move |stream, piece| {
        assert_eq!(stream, Stream::Out);
        ear.lock().unwrap().extend_from_slice(piece);
    });
    let mut running = run.start().unwrap();
    running.input().as_mut().unwrap().write_all(b"one\n").unwrap();
    let until = Instant::now() + Duration::from_secs(30);
    while heard.lock().unwrap().as_slice() != b"one\n" {
        assert!(Instant::now() < until && running.runs());
        std::thread::sleep(Duration::from_millis(5));
    }
    running.input().as_mut().unwrap().write_all(b"two\n").unwrap();
    let ran = running.wait();
    assert_eq!((ran.end, ran.out.text().as_ref()), (End::Code(7), "one\ntwo\n"));
}

#[test]
fn a_running_program_ends_when_its_value_goes() {
    let running = child(&["wait"], LONG).start().unwrap();
    let number = running.number().unwrap();
    assert_eq!(Process::of(number).unwrap().runs(), Runs::Yes);
    drop(running);
    assert!(goes(number));
}

#[test]
fn a_program_that_is_left_says_how_it_ended() {
    let (say, ended) = std::sync::mpsc::channel();
    let number = child(&["code", "3"], LONG).leave(move |end| say.send(end).unwrap()).unwrap();
    assert_eq!(ended.recv_timeout(Duration::from_secs(30)), Ok(End::Code(3)));
    assert!(goes(number));
}

#[test]
fn the_thread_of_the_window_does_not_wait() {
    // a thread of its own: the mark stays on it
    let on_the_window = std::thread::spawn(|| {
        window_thread::mark();
        let refused = child(&["code", "0"], LONG).run().unwrap_err().why;
        // one that runs beside is allowed, and one that is short
        (refused, child(&["code", "0"], LONG).start().is_ok(), child(&["wait"], SHORT).run().is_ok())
    });
    assert_eq!(on_the_window.join().unwrap(), (Why::OnTheWindowThread, true, true));
    assert_eq!(child(&["code", "0"], LONG).run().unwrap().end, End::Code(0));
}

#[cfg(unix)]
mod on_unix {
    use super::*;

    #[test]
    fn a_program_that_ignores_the_word_to_end_is_ended_by_force() {
        let grace = Duration::from_millis(300);
        let (ran, took) = timed(child(&["stubborn"], Time::AtMost(Duration::from_secs(1))).grace(grace));
        assert_eq!((ran.end, ran.out.text().trim()), (End::OverTime(Duration::from_secs(1)), "ready"));
        assert!(took >= Duration::from_secs(1) + grace && took < Duration::from_secs(10), "{took:?}");
        // one that obeys is not kept waiting for the grace
        let (_, took) = timed(child(&["wait"], SHORT).grace(Duration::from_secs(30)));
        assert!(took < Duration::from_secs(10), "{took:?}");
    }

    #[test]
    fn a_child_in_a_session_of_its_own_holds_the_output_open_and_nobody_waits_for_it() {
        let drain = Duration::from_millis(300);
        let (ran, took) = timed(child(&["leaves-a-far-child"], LONG).drain(drain));
        assert_eq!((ran.end, ran.out.rest), (End::Code(0), Rest::StillOpen { dropped: 0 }));
        assert!(took < Duration::from_secs(10), "{took:?}");
        let far = Process::of(printed(&ran)).unwrap();
        assert_eq!(far.runs(), Runs::Yes);
        assert_eq!(far.end(What::TheProcess), Ended::Told);
    }

    #[test]
    fn a_reader_does_not_wait_for_a_child_in_a_session_of_its_own() {
        let run = child(&["leaves-a-far-child"], LONG).drain(Duration::from_millis(200));
        let mut number = String::new();
        let (more, ran) = run
            .read_by(|out| {
                out.read_line(&mut number).unwrap();
                out.read_line(&mut String::new()).map_err(|e| e.kind())
            })
            .unwrap();
        assert_eq!((more, ran.end), (Err(std::io::ErrorKind::TimedOut), End::Code(0)));
        assert_eq!(Process::of(number.trim().parse().unwrap()).unwrap().end(What::TheProcess), Ended::Told);
    }

    #[test]
    fn it_has_no_terminal_to_ask_at() {
        assert_eq!(child(&["terminal"], LONG).run().unwrap().out.text().trim(), "none");
    }

    #[test]
    fn a_signal_and_a_missing_interpreter_have_their_own_words() {
        let ran = Run::new(Program::on_path("sh"), ["-c", "kill -9 $$"], Env::Empty, LONG).run().unwrap();
        assert_eq!(ran.end, End::Signal(9));
        let room = Room::new("script");
        let file = room.join("script");
        std::fs::write(&file, "#!/no/such/shell\n").unwrap();
        std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let why = || Run::new(Program::File(file.clone()), ["x"], Env::Empty, LONG).run().unwrap_err().why;
        assert_eq!(why(), Why::NoInterpreter);
        // the C library would give this one to /bin/sh
        std::fs::write(&file, "exit 0\n").unwrap();
        assert_eq!(why(), Why::OtherMachine);
    }

    /// As after a build: the file is there, and somebody still has it open to write.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_program_that_is_still_being_written_starts_a_moment_later() {
        let room = Room::new("busy");
        let file = room.join("child");
        std::fs::copy(env!("CARGO_BIN_EXE_run-program-child"), &file).unwrap();
        let open = std::fs::File::options().append(true).open(&file).unwrap();
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(open);
        });
        let ran = Run::new(Program::File(file.clone()), ["code", "3"], Env::Empty, LONG).run();
        writer.join().unwrap();
        assert_eq!(ran.unwrap().end, End::Code(3));
    }
}

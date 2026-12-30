use super::*;

#[test]
fn words_are_read_back_and_others_name_nobody() {
    let process = Process { number: 4711, moment: "123-ab-cd".to_string() };
    assert_eq!(process.to_string().parse(), Ok(process));
    for text in ["", "4711", "4711 ", "x 1-a", "0 1-a", "1 1-a", "4294967295 1-a", "-5 1-a", "4711 1 2", "4711 1\n5"] {
        assert_eq!(text.parse::<Process>(), Err(NoProcess), "{text:?}");
    }
}

#[test]
fn this_process_runs_and_an_earlier_one_with_its_number_does_not() {
    let here = Process::of(std::process::id()).unwrap();
    assert_eq!(here.runs(), Runs::Yes);
    assert_eq!(here.to_string().parse(), Ok(here.clone()));
    let (name, file) = (here.name().unwrap(), std::env::current_exe().unwrap());
    assert!(name.len() >= 10 && file.file_name().unwrap().to_string_lossy().starts_with(&name), "{name}");
    let earlier = Process { moment: format!("1{}", here.moment), ..here };
    assert_eq!((earlier.runs(), earlier.name().map_err(|e| e.kind())), (Runs::No, Err(io::ErrorKind::NotFound)));
}

#[test]
fn no_answer_of_the_system_is_not_the_end_of_a_process() {
    let process = Process { number: 4711, moment: "1-a".to_string() };
    assert_eq!(process.against(Err(io::ErrorKind::NotFound.into())), Runs::No);
    for kind in [io::ErrorKind::PermissionDenied, io::ErrorKind::Unsupported] {
        assert_eq!(process.against(Err(kind.into())), Runs::NotKnown(kind));
    }
}

#[cfg(unix)]
mod on_unix {
    use std::{
        os::unix::process::CommandExt,
        process::{Child, Command},
    };

    use super::*;

    /// A child in a group of its own that does what the words say.
    fn child_of(words: &[&str]) -> Command {
        let mut command = Command::new(azul_testroom::child());
        command.args(words).process_group(0);
        command
    }

    fn sleeping() -> Child {
        child_of(&["wait", "120000"]).spawn().unwrap()
    }

    /// A child and what it is.
    fn begun(mut command: Command) -> (Child, Process) {
        let child = command.spawn().unwrap();
        let process = Process::of(child.id()).unwrap();
        (child, process)
    }

    #[test]
    fn a_process_runs_until_somebody_has_waited_for_its_end() {
        let mut child = sleeping();
        let process = Process::of(child.id()).unwrap();
        assert_eq!(process.runs(), Runs::Yes);
        assert_eq!(process.end(What::TheProcess), Ended::Told);
        assert!(!child.wait().unwrap().success());
        assert_eq!(process.runs(), Runs::No);
        assert_eq!(process.end(What::TheProcess), Ended::Gone);
        assert_eq!(process.end(What::ItsGroup), Ended::Gone);
    }

    /// Waits for the end of a child without taking its number away: nobody has waited for it after this.
    fn has_ended(child: &Child) {
        // SAFETY: the struct holds numbers only, all zero is a value of it, and it lives until the call returns.
        let mut about: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: as above.
        assert_eq!(unsafe { libc::waitid(libc::P_PID, child.id(), &raw mut about, libc::WEXITED | libc::WNOWAIT) }, 0);
    }

    #[test]
    fn a_child_that_has_ended_counts_until_its_parent_has_waited() {
        let mut child = child_of(&[]).spawn().unwrap();
        has_ended(&child);
        // a program that ends at once has a moment all the same
        let process = Process::of(child.id()).unwrap();
        assert_eq!(process.runs(), Runs::Yes);
        child.wait().unwrap();
        assert_eq!(process.runs(), Runs::No);
    }

    #[test]
    fn another_process_with_the_number_is_left_alone() {
        let mut child = sleeping();
        let real = Process::of(child.id()).unwrap();
        let earlier = Process { number: child.id(), moment: format!("1-{}", real.moment.split_once('-').unwrap().1) };
        let before_the_start = Process { number: child.id(), moment: "1-another-start".to_string() };
        for other in [earlier, before_the_start] {
            assert_eq!(other.runs(), Runs::No);
            assert_eq!(other.end(What::TheProcess), Ended::Gone);
            assert_eq!(other.end(What::ItsGroup), Ended::Gone);
        }
        assert_eq!(child.try_wait().unwrap(), None);
        assert_eq!(real.end(What::ItsGroup), Ended::Told);
        child.wait().unwrap();
    }

    #[test]
    fn a_group_ends_also_when_the_one_that_led_it_is_gone() {
        let mut command = child_of(&["leave", "120000", "out", "{child}"]);
        command.stdout(std::process::Stdio::piped());
        let (mut child, process) = begun(command);
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(child.stdout.take().unwrap()), &mut line).unwrap();
        child.wait().unwrap();
        let left = Process::of(line.trim().parse().unwrap()).unwrap();
        assert_eq!((process.runs(), left.runs()), (Runs::No, Runs::Yes));
        // a process that got the number later than anybody in the group began: the group is not its own
        let later = Process { number: process.number, moment: format!("9{}", process.moment) };
        assert_eq!((later.end(What::ItsGroup), left.runs()), (Ended::NotItsGroup, Runs::Yes));
        // the words of a damaged file: the start of the machine is right, the moment is no number
        let damaged = Process { number: process.number, moment: format!("x{}", process.moment) };
        assert_eq!((damaged.end(What::ItsGroup), left.runs()), (Ended::Failed(io::ErrorKind::InvalidData), Runs::Yes));
        assert_eq!(process.end(What::ItsGroup), Ended::Told);
        for _ in 0..200 {
            // whoever took it over waits for it
            if left.runs() == Runs::No {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("{left} goes on");
    }

    #[test]
    fn a_group_ends_also_while_nobody_has_waited_for_the_one_that_led_it() {
        let mut command = child_of(&["leave", "120000", "out", "{child}"]);
        command.stdout(std::process::Stdio::piped());
        let (mut child, process) = begun(command);
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(child.stdout.take().unwrap()), &mut line).unwrap();
        let left = Process::of(line.trim().parse().unwrap()).unwrap();
        has_ended(&child);
        assert_eq!((process.runs(), left.runs()), (Runs::Yes, Runs::Yes));
        assert_eq!(process.end(What::ItsGroup), Ended::Told);
        child.wait().unwrap();
        assert!((0..200).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            left.runs() == Runs::No
        }), "{left} goes on");
    }

    #[test]
    fn a_process_in_the_group_of_others_does_not_take_them_along() {
        let mut command = Command::new(azul_testroom::child());
        command.args(["wait", "120000"]);
        let (mut child, process) = begun(command);
        assert_eq!(process.end(What::ItsGroup), Ended::NoGroup);
        assert_eq!(child.try_wait().unwrap(), None);
        assert_eq!(process.end(What::TheProcess), Ended::Told);
        child.wait().unwrap();
    }

    #[test]
    fn the_system_itself_is_no_process_to_end() {
        for number in [0, 1, u32::MAX] {
            assert_eq!(Process::of(number).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        }
        assert_eq!(Process::of(i32::MAX as u32).unwrap_err().kind(), io::ErrorKind::NotFound);
    }
}

#[cfg(windows)]
mod on_windows {
    use std::process::{Command, Stdio};

    use super::*;

    #[test]
    fn only_the_process_itself_ends() {
        let mut child = Command::new(azul_testroom::child()).args(["wait", "120000"]).stdin(Stdio::null()).spawn().unwrap();
        let process = Process::of(child.id()).unwrap();
        let earlier = Process { moment: format!("1{}", process.moment), ..process.clone() };
        assert_eq!((earlier.end(What::TheProcess), earlier.end(What::ItsGroup)), (Ended::Gone, Ended::Gone));
        // there are no groups, and nothing ends in place of one
        assert_eq!(process.end(What::ItsGroup), Ended::NoGroup);
        assert_eq!((process.runs(), child.try_wait().unwrap()), (Runs::Yes, None));
        assert_eq!(process.end(What::TheProcess), Ended::Told);
        assert_eq!(child.wait().unwrap().code(), Some(1));
        // `child` still has a handle, so the number is not given to anybody else
        assert_eq!((process.runs(), process.end(What::TheProcess), process.end(What::ItsGroup)), (Runs::No, Ended::Gone, Ended::Gone));
    }
}

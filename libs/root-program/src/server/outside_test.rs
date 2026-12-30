use std::{
    cell::{Cell, RefCell},
    io::{Read as _, Write as _},
    net::TcpListener,
    path::PathBuf,
};

use azlin_known::Why;

use super::*;
use crate::server::system::text_of;

fn name(text: &str) -> DnsName {
    DnsName::try_from(text.to_string()).unwrap()
}

/// A server that starts the second process and prints this for it.
struct Prints {
    said: Said,
    asked: RefCell<Vec<(String, String)>>,
}

impl System for Prints {
    fn path(&self, program: &str) -> Read<PathBuf> {
        panic!("{program}")
    }

    fn said(&self, program: &str, words: &[&str], input: Input, _time: Duration) -> Said {
        self.asked.borrow_mut().push(([&[program][..], words].concat().join(" "), text_of(&input).to_string()));
        self.said.clone()
    }
}

fn prints(printed: &str) -> Prints {
    Prints { said: Said::Code { code: 0, printed: printed.to_string() }, asked: RefCell::default() }
}

#[test]
fn another_process_without_rights_asks_the_others() {
    let system = prints(r#"{"knocked":[{"greeted":{"code":220}},"refused"]}"#);
    let hosts = [name("one.example"), name("two.example")];
    assert_eq!(knock(&system, &hosts, 25), Some(vec![Knock::Greeted { code: 220 }, Knock::Refused]));
    let asked = system.asked.borrow();
    let [(words, input)] = &asked[..] else { panic!("{asked:?}") };
    assert!(words.starts_with("systemd-run ") && words.contains(" --property=DynamicUser=yes ") && words.ends_with(" -- /usr/local/bin/azlin-root outside"), "{words}");
    assert_eq!(input, r#"{"knock":{"hosts":["one.example","two.example"],"port":25}}"#);
}

/// The second process reads what others write. Whatever it became, its answer is a list of numbers and words of ours, or it counts for nothing.
#[test]
fn an_answer_that_does_not_fit_the_question_is_none() {
    let names = [name("one.example"), name("two.example")];
    let not = vec![Seen::NotKnown, Seen::NotKnown];
    assert_eq!(addresses(&prints(r#"{"addresses":[{"known":["127.0.0.2"]},{"known":[]}]}"#), &names), [Seen::Known(vec![Ipv4Addr::new(127, 0, 0, 2)]), Seen::Known(Vec::new())]);
    for printed in ["", "null", r#"{"addresses":[{"known":[]}]}"#, r#"{"addresses":[{"known":["$(reboot)"]},{"known":[]}]}"#, r#"{"knocked":["refused","refused"]}"#] {
        assert_eq!(addresses(&prints(printed), &names), not, "{printed}");
    }
    for said in [Said::NotThere, Said::NoAnswer, Said::Code { code: 2, printed: r#"{"addresses":[{"known":[]},{"known":[]}]}"#.to_string() }] {
        assert_eq!(addresses(&Prints { said, asked: RefCell::default() }, &names), not);
    }
    assert_eq!(knock(&prints(r#"{"knocked":["refused"]}"#), &names, 25), None);
}

#[test]
fn each_name_waits_for_the_one_before_and_a_failure_is_no_empty_answer() {
    let waits = Cell::new(0);
    let look = |name: &str| match name {
        "listed.example" => Read::Known(vec![Ipv4Addr::new(127, 0, 0, 4); 100]),
        "clear.example" => Read::NotThere,
        _ => Read::NotKnown(Why::NoAnswer),
    };
    let wait = |time| {
        assert_eq!(time, BETWEEN_NAMES);
        waits.set(waits.get() + 1);
    };
    let found = in_turn(&[name("listed.example"), name("clear.example"), name("other.example")], &look, &wait);
    assert_eq!(found, [Seen::Known(vec![Ipv4Addr::new(127, 0, 0, 4); ADDRESSES_MOST]), Seen::Known(Vec::new()), Seen::NotKnown]);
    assert_eq!(waits.get(), 2);
}

/// A computer that takes one connection and says this.
fn says(text: &'static [u8]) -> SocketAddr {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let place = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.write_all(text).unwrap();
        // the caller hangs up first
        assert_eq!(stream.read(&mut [0_u8; 16]).unwrap_or(0), 0, "no word is sent to a mail server");
    });
    place
}

#[test]
fn a_greeting_is_a_number_and_everything_else_is_said_as_it_is() {
    let times = Times { connect: Duration::from_secs(5), greeting: Duration::from_millis(300) };
    assert_eq!(call(vec![says(b"220 mx.example.net ESMTP\r\n")], times), Knock::Greeted { code: 220 });
    assert_eq!(call(vec![says(b"554-no\r\n554 mail from here\r\n")], times), Knock::Greeted { code: 554 });
    assert_eq!(call(vec![says(b"SSH-2.0-OpenSSH_9.8\r\n")], times), Knock::Failed);
    assert_eq!(call(vec![says(b"220 begun")], times), Knock::Silent);
    assert_eq!(call(vec![says(b"")], times), Knock::Silent);
    assert_eq!(call(Vec::new(), times), Knock::NoName);
    let nobody = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap();
    assert_eq!(call(vec![nobody], times), Knock::Refused);
    // the next address of the host is tried
    assert_eq!(call(vec![nobody, says(b"220 two\r\n")], times), Knock::Greeted { code: 220 });
}

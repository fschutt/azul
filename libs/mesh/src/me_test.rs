use std::{
    net::{TcpListener, TcpStream},
    sync::Mutex,
    thread,
};

use super::*;
use crate::{
    help::{keys, me, place, KIND},
    link::{answer, call, Link},
};

/// Every proof that was asked for: its part, its network and who reads it.
type Asked = Arc<Mutex<Vec<(Part, String, Id)>>>;

/// Keys that lie in another program: this one hears the public halves, and each proof is asked for.
struct Elsewhere {
    keys: SigningKeys,
    runs: bool,
    asked: Asked,
}

impl Keys for Elsewhere {
    fn public(&self) -> VerifyKeys {
        self.keys.verify_keys()
    }

    fn prove(&self, wanted: &Wanted<'_>) -> Result<Vec<u8>, NotProved> {
        self.asked.lock().unwrap().push((wanted.part, wanted.network.to_string(), *wanted.other));
        if self.runs { self.keys.prove(wanted) } else { Err(NotProved::NoAnswer("the program with the keys starts anew".to_string())) }
    }
}

fn elsewhere(runs: bool) -> (Me, Asked) {
    let asked = Asked::default();
    let keys = Elsewhere { keys: keys().1, runs, asked: Arc::clone(&asked) };
    let me = Me::new(keys, Arc::new(azlin_tls::strict_provider()), Members::new(KIND, |_, _| Member::Yes)).unwrap();
    (me, asked)
}

fn meet(caller: &Me, answerer: &Me) -> (Result<Link, Fault>, Result<Link, Fault>) {
    let soon = Instant::now() + Duration::from_secs(20);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let one = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let two = listener.accept().unwrap().0;
    thread::scope(|threads| {
        let answered = threads.spawn(|| answer(answerer, place(), two, Vec::new()));
        (call(caller, one, "main", answerer.id(), soon), answered.join().unwrap())
    })
}

#[test]
fn a_server_proves_itself_with_keys_in_another_program() {
    let (a, asked_a) = elsewhere(true);
    let (b, asked_b) = elsewhere(true);
    let (one, two) = meet(&a, &b);
    assert_eq!((one.unwrap().peer(), two.unwrap().peer()), (b.id(), a.id()));
    assert_eq!(*asked_a.lock().unwrap(), [(Part::Caller, "main".to_string(), *b.id())]);
    assert_eq!(*asked_b.lock().unwrap(), [(Part::Answerer, "main".to_string(), *a.id())]);
}

#[test]
fn without_an_answer_from_the_program_with_the_keys_there_is_no_link() {
    let (dead, _) = elsewhere(false);
    let other = me();
    let (called, _) = meet(&dead, &other);
    let fault = called.unwrap_err();
    assert!(matches!(fault, Fault::Own(NotProved::NoAnswer(_))), "{fault}");
    assert!(fault.to_string().contains("starts anew"), "{fault}");
    let (called, answered) = meet(&other, &dead);
    assert!(called.is_err());
    assert!(matches!(answered, Err(Fault::Own(NotProved::NoAnswer(_)))));
}

use std::{sync::mpsc, time::Instant};

use super::*;
use crate::{
    alert::What,
    help::{alert, keys, NOW},
};

/// A line where the server "slow" never answers and "bad" fails the first two times.
struct Test {
    out: Mutex<mpsc::Sender<(String, Question)>>,
    fails: Mutex<u32>,
}

impl Line for Test {
    fn ask(&self, server: &str, question: &[u8], wait: Duration) -> Result<Vec<u8>, String> {
        if server == "slow" {
            thread::sleep(wait);
            return Err("no answer".into());
        }
        if server == "bad" {
            let mut fails = self.fails.lock().unwrap();
            if *fails < 2 {
                *fails += 1;
                return Err("broken".into());
            }
        }
        self.out.lock().unwrap().send((server.to_string(), serde_json::from_slice(question).unwrap())).unwrap();
        Ok(serde_json::to_vec(&Reply::Taken).unwrap())
    }
}

#[test]
fn a_server_that_hangs_holds_up_no_other_and_a_failed_alert_goes_again() {
    let (out, came) = mpsc::channel();
    let mut tell = Tell::new(Arc::new(Test { out: Mutex::new(out), fails: Mutex::new(0) }), Arc::new(|_| {}));
    let servers: Vec<String> = ["slow", "bad", "good"].map(String::from).into();
    assert_eq!(tell.servers(servers.iter()).len(), 3);
    assert!(tell.servers(servers.iter()).is_empty());
    let keys = keys().1;
    let begun = Instant::now();
    tell.alert("a-1", NOW, &Signed::sign(&alert(&keys, 1, What::Ends), &keys).unwrap(), None);
    assert_eq!(came.recv_timeout(Duration::from_secs(3)).unwrap().0, "good");
    assert!(begun.elapsed() < Duration::from_secs(1));
    assert_eq!(came.recv_timeout(Duration::from_secs(4)).unwrap().0, "bad");
    assert!(!tell.is_done());
}

#[test]
fn what_is_left_out_is_told_when_the_server_takes_again() {
    let (out, _came) = mpsc::channel();
    let mut tell = Tell::new(Arc::new(Test { out: Mutex::new(out), fails: Mutex::new(0) }), Arc::new(|_| {}));
    tell.servers(["slow".to_string()].iter());
    let keys = keys().1;
    let signed = Signed::sign(&alert(&keys, 1, What::Ends), &keys).unwrap();
    for number in 0..MOST_WAITING / 2 + 3 {
        tell.alert(&number.to_string(), NOW, &signed, None);
    }
    assert_eq!(tell.left_out(), 0, "no word that would be left out too");
    tell.mails["slow"].lock().alerts.pop_back();
    assert_eq!(tell.left_out(), 3);
    assert_eq!(tell.left_out(), 0);
}

#[test]
fn a_sign_in_goes_before_the_alerts_that_wait_and_each_one_arrives_once() {
    let (out, came) = mpsc::channel();
    let mut tell = Tell::new(Arc::new(Test { out: Mutex::new(out), fails: Mutex::new(0) }), Arc::new(|_| {}));
    tell.servers(["bad".to_string()].iter());
    let keys = keys().1;
    let give = |number: u64, what: What| tell.alert(&number.to_string(), NOW, &Signed::sign(&alert(&keys, number, what), &keys).unwrap(), None);
    let child = |process: u32| What::Child { service: "azrun".into(), program: format!("p{process}"), process };
    give(1, child(1));
    give(2, child(2));
    give(3, What::SignIn { user: "web".into(), has_shell: false, from: crate::alert::Origin::NotKnown });
    // the line fails twice, so all three wait before the first one arrives
    let mut numbers = Vec::new();
    for _ in 0..3 {
        let Question::Alert { signed } = came.recv_timeout(Duration::from_secs(9)).unwrap().1 else { panic!("no alert") };
        numbers.push(signed.read::<Alert>().unwrap().number);
    }
    assert_eq!(numbers, [3, 1, 2]);
    assert!(came.recv_timeout(Duration::from_millis(200)).is_err() && tell.is_done());
}

#[test]
fn a_flood_that_any_program_can_cause_leaves_the_way_free_for_a_sign_in() {
    let (out, _came) = mpsc::channel();
    let mut tell = Tell::new(Arc::new(Test { out: Mutex::new(out), fails: Mutex::new(0) }), Arc::new(|_| {}));
    tell.servers(["slow".to_string()].iter());
    let keys = keys().1;
    let signed = |number, what| Signed::sign(&alert(&keys, number, what), &keys).unwrap();
    let child = signed(1, What::Child { service: "azrun".into(), program: "a".into(), process: 7 });
    for number in 0..600 {
        tell.alert(&number.to_string(), NOW, &child, None);
    }
    tell.alert("sign-in", NOW, &signed(601, What::SignIn { user: "web".into(), has_shell: false, from: crate::alert::Origin::NotKnown }), None);
    let waiting: Vec<String> = tell.mails["slow"].lock().alerts.iter().map(|letter| letter.name.clone()).collect();
    assert_eq!((waiting.len(), waiting.last().map(String::as_str)), (MOST_WAITING / 2 + 1, Some("sign-in")));
    let first = tell.mails["slow"].lock().first().cloned().unwrap();
    assert_eq!(first.name, "sign-in", "it was made last and goes first");
    assert_eq!(tell.left_out(), 0, "it is told when the server takes again");
}

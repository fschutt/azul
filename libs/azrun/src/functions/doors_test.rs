use std::{os::unix::net::UnixListener, thread};

use super::*;
use crate::testkit::Scratch;

fn function(name: &str, reach: &[(&str, u16)]) -> Function {
    let reach = reach.iter().map(|(host, port)| ((*host).to_string(), *port)).collect();
    Function { name: name.to_string(), code: super::super::set::Code::Function("f".to_string()), hook: false, reach, time_ms: 10, memory_bytes: 1 << 20, output_bytes: 2, env: Vec::new() }
}

/// Answers each connection with the lines that it gets.
fn place(path: PathBuf, first: &'static str) {
    let listener = UnixListener::bind(path).unwrap();
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut line = String::new();
            if !first.is_empty() {
                BufReader::new(stream.try_clone().unwrap()).read_line(&mut line).unwrap();
            }
            stream.write_all(format!("{first}{line}end\n").as_bytes()).unwrap();
        }
    });
}

#[test]
fn a_sandbox_gets_the_connections_of_its_function_and_no_other() {
    let dir = Scratch::new("doors");
    let (database, reach) = (dir.path().join("d"), dir.path().join("r"));
    place(database.clone(), "");
    place(reach.clone(), "ok\n");
    let open = Arc::new(Open { database: Some(database), from: DatabaseFrom::TheStart, reach_socket: Some(reach), site: "a.test".to_string(), version: 3, function: OnceLock::new() });
    let (ours, theirs) = UnixStream::pair().unwrap();
    let served = Arc::clone(&open);
    let serving = thread::spawn(move || served.serve(&ours, &|_| {}));
    let lines = |connection: UnixStream| BufReader::new(connection).lines().map(Result::unwrap).collect::<Vec<_>>();
    assert_eq!(lines(ask(&theirs, DATABASE_HOST, DATABASE_PORT).unwrap().unwrap()), ["end"]);
    assert_eq!(ask(&theirs, "pay.test", 443).unwrap().unwrap_err(), Word::Refused, "before a function may go there");
    open.for_function(&function("pay", &[("pay.test", 443)])).unwrap();
    let said = lines(ask(&theirs, "PAY.test", 443).unwrap().unwrap());
    assert!(said[0].contains("\"function\":\"pay\"") && said[0].contains("\"host\":\"pay.test\"") && said[0].contains("a.test"), "{said:?}");
    for (host, port) in [("pay.test", 80), ("other.test", 443), ("/run/azrun/azrun.sock", 0)] {
        assert_eq!(ask(&theirs, host, port).unwrap().unwrap_err(), Word::Refused, "{host}:{port}");
    }
    open.for_function(&function("other", &[("other.test", 443)])).unwrap_err();
    assert_eq!(ask(&theirs, "other.test", 443).unwrap().unwrap_err(), Word::Refused, "one sandbox never has the places of two functions");
    // Something that is no question ends the way.
    (&theirs).write_all(b"GET / HTTP/1.1\n").unwrap();
    serving.join().unwrap();
}

#[test]
fn a_program_of_the_site_reaches_the_database_only_for_a_function_that_uses_it() {
    let own = |name: &str, env: &[(&str, &str)]| Function {
        code: super::super::set::Code::Module(name.to_string()),
        env: env.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect(),
        ..function(name, &[("pay.test", 443)])
    };
    let dir = Scratch::new("doors-own");
    let database = dir.path().join("d");
    place(database.clone(), "");
    for (called, may) in [(own("orders", &[("DATABASE_URL", "")]), true), (own("webhook", &[("HOOK_KEY", "k")]), false)] {
        let open = Arc::new(Open { database: Some(database.clone()), from: DatabaseFrom::TheCall, reach_socket: None, site: "a.test".to_string(), version: 3, function: OnceLock::new() });
        let (ours, theirs) = UnixStream::pair().unwrap();
        let served = Arc::clone(&open);
        let serving = thread::spawn(move || served.serve(&ours, &|_| {}));
        assert!(open.at_the_start().is_empty());
        assert_eq!(ask(&theirs, DATABASE_HOST, DATABASE_PORT).unwrap().unwrap_err(), Word::Refused, "before the call");
        open.for_function(&called).unwrap();
        assert_eq!(ask(&theirs, DATABASE_HOST, DATABASE_PORT).unwrap().is_ok(), may, "{}", called.name);
        assert_eq!(open.with_the_call(&called).contains(&(DATABASE_HOST, DATABASE_PORT)), may, "{}", called.name);
        drop(theirs);
        serving.join().unwrap();
    }
}

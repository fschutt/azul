use std::{
    net::TcpListener,
    time::Instant,
};

use super::*;

const WAIT: Duration = Duration::from_secs(5);

fn callers() -> Callers {
    Callers::find(&(20_000..=29_999)).unwrap()
}

#[test]
fn an_app_is_called_from_the_ports_that_it_is_told() {
    let (callers, app) = (callers(), TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap());
    let listens = callers.listens(app.local_addr().unwrap().port(), Path::new(""));
    // All of them stay open: each has a port of its own.
    let open: Vec<(TcpStream, u16)> = (0..20)
        .map(|_| {
            let stream = callers.call(listens.port, WAIT).unwrap();
            let (_, from) = app.accept().unwrap();
            assert!(from.ip() == Ipv4Addr::LOCALHOST && listens.from.contains(&from.port()), "{from} is not of {:?}", listens.from);
            (stream, from.port())
        })
        .collect();
    let mut ports: Vec<u16> = open.iter().map(|(_, port)| *port).collect();
    ports.sort_unstable();
    ports.dedup();
    assert_eq!(ports.len(), 20);
}

#[test]
fn one_port_calls_two_apps_and_the_next_one_steps_in_where_it_is_taken() {
    let callers = callers();
    let apps = [0, 1].map(|_| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap());
    let ports = apps.each_ref().map(|app| app.local_addr().unwrap().port());
    let from = |stream: &TcpStream| stream.local_addr().unwrap().port();
    let first = callers.call(ports[0], WAIT).unwrap();
    callers.next.store(0, Ordering::Relaxed);
    let second = callers.call(ports[0], WAIT).unwrap();
    assert_ne!(from(&first), from(&second));
    if cfg!(target_os = "linux") {
        callers.next.store(0, Ordering::Relaxed);
        assert_eq!(from(&callers.call(ports[1], WAIT).unwrap()), from(&first));
    }
}

#[test]
fn an_app_that_is_gone_refuses_and_the_row_keeps_away_from_apps_and_listeners() {
    let callers = callers();
    let gone = { TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port() };
    let began = Instant::now();
    assert_eq!(callers.call(gone, WAIT).unwrap_err().kind(), io::ErrorKind::ConnectionRefused);
    assert!(began.elapsed() < WAIT);
    // Somebody listens in the row, or it belongs to the apps: another row is taken.
    let _listener = TcpListener::bind((Ipv4Addr::LOCALHOST, callers.first + 7)).unwrap();
    assert_ne!(self::callers().first, callers.first);
    assert!(Callers::find(&(20_000..=32_767)).unwrap().first < 20_000);
    assert!(Callers::find(&(1024..=65_535)).is_none());
}

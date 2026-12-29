//! A run that was told to stop gives up at the places a change can describe (REVIEW28 RF31, library
//! half): `fleet::flash` asks before the wait, before each copy and before the script that formats
//! the disks, and `wait_port` asks at each try. The driver drops a command's future at its next
//! await; these are the places a change in the middle of an external step is not dropped at.

use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::mpsc;

use super::*;
use crate::ctl::stub_http::closed_port;
use crate::ctl::target;

/// A run whose cancel flag is already set, entered for the test.
fn cancelled_run() -> (std::sync::Arc<crate::ctx::Run>, crate::ctx::Entered) {
    let io = crate::Io::new(std::io::sink(), std::io::sink());
    io.cancel.store(true, Ordering::Relaxed);
    crate::ctx::begin(io)
}

fn rescue_boot() -> BootDisk {
    BootDisk {
        device: "/dev/disk/by-id/nvme-boot".into(),
        data: true,
        meta: None,
    }
}

/// How long a test waits for a connection that is on its way: the bound of a FAILURE, never a pace
/// (the wait ends the moment the kernel hands the connection over).
const CONNECTION_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// A listener on a free local port that says over a channel who connected, in the order the kernel
/// handed the connections over. The tests of the waits asked a non-blocking `accept()` right after
/// the client's `connect()` had returned, and took a connection that was not there yet for none:
/// on macOS the last step of a loopback handshake runs on a thread of the kernel's own, so the
/// client is connected a moment before the listener has the connection (X-C5B-1: the test of the
/// wait failed on `listener.accept().is_ok()` in about one run of 400, alone). This one blocks in
/// `accept()` on a thread of its own, and the test waits for what it took: an event, not a poll.
struct Listening {
    port: u16,
    taken: mpsc::Receiver<SocketAddr>,
}

impl Listening {
    /// Listens on a free local port and takes `n` connections (then the thread ends and the port
    /// closes; a test that ends early leaves it blocked in `accept` until the process ends).
    fn take(n: usize) -> Listening {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (said, taken) = mpsc::channel();
        std::thread::spawn(move || {
            for _ in 0..n {
                match listener.accept() {
                    Ok((_stream, peer)) if said.send(peer).is_ok() => {}
                    _ => return,
                }
            }
        });
        Listening { port, taken }
    }

    /// The next connection taken: the client's address. Waits for the event.
    fn next(&self, what: &str) -> SocketAddr {
        match self.taken.recv_timeout(CONNECTION_WAIT) {
            Ok(peer) => peer,
            Err(e) => panic!("{what}: no connection came within {CONNECTION_WAIT:?} ({e})"),
        }
    }

    /// That nothing connected before this call, said by the test's own knock: what a run opened
    /// before it returned was connected when it returned (`connect` is synchronous) and sits ahead
    /// of the knock in the queue, so the first connection taken is the knock's exactly when the run
    /// opened none. Absence cannot be waited for; this makes the listener say it. Returns the knock,
    /// which the test keeps open while it goes on (its port stays taken).
    fn nothing_came_first(&self, why: &str) -> TcpStream {
        let knock = TcpStream::connect(("127.0.0.1", self.port)).expect("the test's own knock");
        let own = knock.local_addr().expect("the knock's address");
        let first = self.next("the test's own knock");
        assert_eq!(
            first, own,
            "{why}: the first connection taken was {first}, not the test's own knock ({own})"
        );
        knock
    }
}

/// The wait for a rescue system opened a connection first and asked later, so a run cancelled before
/// the wait still knocked on the server (and, on an open port, went on to copy and format). A
/// listener on a local port stands for the server: a cancelled run gives up without connecting.
#[test]
fn rf31_a_cancelled_run_waits_for_no_port_and_opens_no_connection() {
    let server = Listening::take(2);
    {
        let (_run, _entered) = cancelled_run();
        let e =
            wait_port("127.0.0.1", server.port, "SSH", Secs::new(60)).expect_err("a cancelled run");
        assert!(format!("{e:#}").contains("cancelled"), "{e:#}");
    }
    let _knock =
        server.nothing_came_first("a connection was opened for a run that was told to stop");
    // a run that goes on connects at once
    let (_run, _entered) = crate::ctx::begin(crate::Io::new(std::io::sink(), std::io::sink()));
    wait_port("127.0.0.1", server.port, "SSH", Secs::new(60)).expect("an open port");
    server.next("the connection of the wait");
}

/// X-C5B-1, the negative control of the check above: a run that opens its connection BEFORE it asks
/// (the old order of `wait_port`: connect, then look at the flag) is seen. The check is the same
/// call; its first connection is the run's, not the knock's.
#[test]
#[should_panic(expected = "the first connection taken was")]
fn x_c5b_1_a_connection_opened_before_the_ask_fails_the_no_connection_check() {
    let server = Listening::take(2);
    let _opened_first = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    server.nothing_came_first("a connection was opened for a run that was told to stop");
}

/// `flash` of a cancelled run gives up before anything: no tool is looked for, nothing is waited
/// for or copied, no script runs. The old `flash` started with the lookup of ssh and scp and the wait
/// for the rescue system (ten minutes at most), and a cancel was seen when that wait next slept.
#[test]
fn rf31_flash_of_a_cancelled_run_starts_nothing() {
    let (_run, _entered) = cancelled_run();
    let began = std::time::Instant::now();
    let claim = target::claimed_for_test(Server::dedicated("dc1", "2345004"), "203.0.113.13");
    let e = flash(
        &claim,
        Path::new("/cache/generic-x86-v1.img.zst"),
        &"ab".repeat(32),
        "",
        Path::new("/cache/node.toml"),
        &rescue_boot(),
        &["/dev/sdb".to_string()],
        &Walls::of(Labelled::Stop, &claim, Vec::new(), Vec::new()),
        "",
        &[],
        None,
        true,
        false,
    )
    .expect_err("a cancelled run");
    assert!(format!("{e:#}").contains("cancelled"), "{e:#}");
    assert!(
        began.elapsed() < std::time::Duration::from_secs(2),
        "it waited: {:?}",
        began.elapsed()
    );
}

/// The order of the places in `flash`: the first before anything, one after the wait, one before
/// each copy's successor and the last immediately before the script that formats the disks. A cut
/// between two steps is a stop, never the start of the next one. Read through the lexer, tests and
/// comments out.
#[test]
fn rf31_flash_asks_before_the_wait_each_copy_and_the_script_in_that_order() {
    use azlin_proto::pins::{gate, source};
    let text = std::fs::read_to_string(gate::repo().join("iso/crates/azctl/src/ctl/fleet.rs"))
        .expect("fleet.rs");
    let toks = source::without_tests(&source::lex(&text));
    let items = source::items(&toks);
    let flash = items
        .iter()
        .find(|i| i.owner.is_none() && i.name == "flash")
        .expect("flash");
    let t = &flash.toks;
    // the token after `from` that starts `ctx :: checkpoint`
    let ask = |from: usize| -> usize {
        (from..t.len().saturating_sub(3))
            .find(|&i| {
                t[i].is_ident("ctx")
                    && t[i + 1].is_punct(':')
                    && t[i + 2].is_punct(':')
                    && t[i + 3].is_ident("checkpoint")
            })
            .unwrap_or_else(|| panic!("flash asks no more after token {from}"))
    };
    let call = |name: &str, from: usize| -> usize {
        (from..t.len())
            .find(|&i| t[i].is_ident(name))
            .unwrap_or_else(|| panic!("flash no longer has {name} after token {from}"))
    };
    let first = ask(0);
    let wait = call("wait_ssh", first);
    let after_wait = ask(wait);
    let image = call("copy_image", after_wait);
    let before_toml = ask(image);
    let toml = call("copy_toml", before_toml);
    let before_script = ask(toml);
    let script = call("provision", before_script);
    assert!(
        first < wait && wait < after_wait && after_wait < image,
        "ask, wait, ask, copy the image"
    );
    assert!(
        image < before_toml && before_toml < toml && toml < before_script && before_script < script,
        "ask before node.toml and before the script"
    );
    // and nothing sits between the last question and the script's start: `ctx::checkpoint()?;`
    // is eight tokens
    assert!(
        script - before_script <= 10,
        "{} tokens between the last question and the script",
        script - before_script
    );
}

// ---- X-DELTA-STRUCT-KIT-4: a stop that comes while a wait sleeps is the typed stop -----------------------

/// X-DELTA-STRUCT-KIT-4: `wait_port` ended a stop that came while it slept between two tries with
/// a sentence (`bail!("cancelled while waiting for ...")`), so a `node provision` that was stopped
/// there ended as a failed run, and every caller that asks `was_cancelled` said it was none. It is
/// the typed stop, with where it was.
#[test]
fn x_delta_struct_kit_4_a_stop_during_the_wait_for_a_port_is_the_typed_stop() {
    let port = closed_port();
    let io = crate::Io::new(std::io::sink(), std::io::sink());
    let cancel = io.cancel.clone();
    let (_run, _entered) = crate::ctx::begin(io);
    let setter = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        cancel.store(true, Ordering::Relaxed);
    });
    let e = wait_port("127.0.0.1", port, "SSH", Secs::new(60)).expect_err("a stopped run");
    setter.join().unwrap();
    assert!(crate::ctx::was_cancelled(&e), "{e:#}");
    assert!(format!("{e:#}").contains("waiting for SSH"), "{e:#}");
}

// ---- X-C5B-1: the port the tests call closed -------------------------------------------------------------

/// A test that needs a connection REFUSED took a port a listener of the process had just let go of
/// (`bind` on port 0, take the number, drop it), and the port was not closed: on macOS a socket made
/// while another thread starts a program is inherited by that program (the close-on-exec flag is set
/// after `socket()`), so the freed port kept listening in the child until it ended, took the
/// connection (`connect` returned `Ok`, so `wait_port` returned for a port nobody serves: `a stopped
/// run: ()` in about one run of thirty of this file's tests together) and reset it when it let go
/// ("Connection reset by peer"). A port below the ephemeral range is held by nothing a test makes.
/// Programs are started the whole time here, as the other tests of the crate do while these run;
/// every try at the closed port is refused.
#[test]
fn x_c5b_1_the_port_the_tests_call_closed_refuses_while_programs_are_started() {
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let starter = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                std::process::Command::new("true")
                    .output()
                    .expect("the program `true` starts");
            }
        })
    };
    // the helper is asked at every try, as a test asks it: a helper that makes a port at each call
    // (the freed port it was) is caught by the program started meanwhile
    let not_refused: Vec<String> = (0..300)
        .filter_map(|i| {
            let addr = SocketAddr::from(([127, 0, 0, 1], closed_port()));
            match TcpStream::connect(addr) {
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => None,
                other => Some(format!("try {i}, {addr}: {other:?}")),
            }
        })
        .collect();
    stop.store(true, Ordering::Relaxed);
    starter.join().expect("the thread that starts programs");
    assert!(
        not_refused.is_empty(),
        "a connection to the closed port was not refused (something listens on it, or a closed port is not one): {not_refused:?}"
    );
}

// ---- X-DELTA-STRUCT-KIT-5: the waits look at the flag --------------------------------------------------

/// The wait for a node's health (ten minutes at most) looked at no flag: a run stopped before it
/// began knocked on the node, and one stopped meanwhile waited out its rounds. A listener on a local
/// port stands for the node: a stopped run opens no connection and ends at once with the stop. The
/// old wait sent its request, and the node never answers: the test gives it five seconds, not ten
/// minutes.
#[tokio::test]
async fn x_delta_struct_kit_5_a_stopped_run_waits_for_no_health_and_opens_no_connection() {
    azinit::util::install_crypto_provider();
    let server = Listening::take(1);
    let (_run, _entered) = cancelled_run();
    let url = format!("http://127.0.0.1:{}/health", server.port);
    let e = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        wait_health_at(&url, None, 600),
    )
    .await
    .expect("a stopped run waited for the node's health")
    .expect_err("a stopped run");
    assert!(crate::ctx::was_cancelled(&e), "{e:#}");
    server.nothing_came_first("a connection was opened for a run that was told to stop");
}

/// The wait for the destination to take the incoming bucket (two minutes) and the wait for every
/// node of both blocks to speak the move's protocol (half an hour, with the move's lease held) ended a
/// stop at their next round, or never. A destination nobody answers for, and two nodes that never
/// reported their protocol: the stopped run ends at once, the one that goes on waits (the
/// positive control cuts it at half a second).
#[test]
fn x_delta_struct_kit_5_a_stopped_move_does_not_wait_for_the_destination_or_the_nodes() {
    use std::time::Duration;
    azinit::util::install_crypto_provider();
    let dir = tempfile::tempdir().unwrap();
    let master = azlin_proto::master::MasterKey::new(0, [3; 32]).entry();
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master)];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        for sql in [
            "insert into blocks(id, name, endpoint, box_pubkey, created_at) values(1, 'b1', 'e', 'k', 1)",
            "insert into nodes(block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at) values(1, 0, 'n1', 's', 'b', 'a:1', 'http://n1', 1)",
        ] {
            ctl.client.execute(sql, vec![]).await.unwrap();
        }
        crate::ctl::faulty_db_tests::sign_rows(&ctl).await;
        // a node that told nothing: a move that goes on waits for it
        let waiting = tokio::time::timeout(
            Duration::from_millis(500),
            wait_move_protocol(&ctl, &[1], "b1"),
        )
        .await;
        assert!(waiting.is_err(), "no heartbeat: the move waits");
        let port = closed_port();
        let dst =
            S3Client::with_static_keys(&format!("http://127.0.0.1:{port}"), "d-x", "ak", "sk");
        let http = azinit::util::http::build_client(Duration::from_secs(5));
        let waiting =
            tokio::time::timeout(Duration::from_millis(500), wait_incoming(&http, &dst, 120)).await;
        assert!(waiting.is_err(), "no destination: the move waits");
        // told to stop, both end at once with the stop
        let (_run, _entered) = cancelled_run();
        let e = tokio::time::timeout(Duration::from_secs(5), wait_move_protocol(&ctl, &[1], "b1"))
            .await
            .expect("a stopped run waited for the nodes")
            .expect_err("a stopped run");
        assert!(crate::ctx::was_cancelled(&e), "{e:#}");
        let e = tokio::time::timeout(Duration::from_secs(5), wait_incoming(&http, &dst, 120))
            .await
            .expect("a stopped run waited for the destination")
            .expect_err("a stopped run");
        assert!(crate::ctx::was_cancelled(&e), "{e:#}");
    });
}

/// A stop that ended a program in the middle (the copy of the image, the provisioning script)
/// leaves the disks of the server in a state the record did not say; one at a checkpoint cuts
/// nothing and adds nothing.
#[test]
fn x_delta_struct_kit_5_a_flash_the_stop_cut_is_recorded_as_maybe_done_and_a_checkpoint_stop_is_not(
) {
    use super::super::tools::{KillWhy, Limits, Program, Ran};
    let out = std::process::Command::new("true").output().unwrap();
    let cut = Ran::Killed(KillWhy::Cancelled, out)
        .finished(
            Program::Ssh,
            "(the provisioning script)",
            Limits::overall(std::time::Duration::from_secs(90 * 60)),
        )
        .expect_err("ended");
    let mut p = Progress::new();
    note_cut_flash(&mut p, &cut, "/dev/nvme0n1", "203.0.113.7");
    assert_eq!(p.completed().len(), 1, "{:?}", p.completed());
    assert!(
        p.completed()[0].starts_with("MAY HAVE BEEN DONE:")
            && p.completed()[0].contains("/dev/nvme0n1")
            && p.completed()[0].contains("203.0.113.7"),
        "{:?}",
        p.completed()
    );
    // a stop at one of flash's checkpoints cuts nothing
    let mut q = Progress::new();
    note_cut_flash(
        &mut q,
        &anyhow::Error::new(crate::ctx::Cancelled),
        "/dev/nvme0n1",
        "203.0.113.7",
    );
    assert!(q.completed().is_empty(), "{:?}", q.completed());
}

/// Both callers of `flash` (`node provision` and `node move`) record what a stop that cut it left,
/// after the call and before the error goes on. Read through the lexer, tests and comments out.
#[test]
fn x_delta_struct_kit_5_both_callers_of_flash_record_a_cut() {
    use azlin_proto::pins::{gate, source};
    for (file, function) in [
        ("fleet.rs", "provision_steps"),
        ("sites.rs", "move_to_server"),
    ] {
        let text =
            std::fs::read_to_string(gate::repo().join("iso/crates/azctl/src/ctl").join(file))
                .unwrap_or_else(|e| panic!("{file}: {e}"));
        let toks = source::without_tests(&source::lex(&text));
        let item = source::items(&toks)
            .into_iter()
            .find(|i| i.owner.is_none() && i.name == function)
            .unwrap_or_else(|| panic!("no function {function}"));
        let t = &item.toks;
        let flash = t
            .iter()
            .position(|x| x.is_ident("flash"))
            .unwrap_or_else(|| panic!("{function} calls no flash"));
        let note = t
            .iter()
            .position(|x| x.is_ident("note_cut_flash"))
            .unwrap_or_else(|| panic!("{function} records no cut of its flash"));
        assert!(
            flash < note,
            "{function}: the cut is recorded after the call"
        );
    }
}

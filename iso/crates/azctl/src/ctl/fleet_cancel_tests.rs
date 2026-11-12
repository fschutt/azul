//! A run that was told to stop gives up at the places a change can describe (REVIEW28 RF31, library
//! half): `fleet::flash` asks before the wait, before each copy and before the script that formats
//! the disks, and `wait_port` asks at each try. The driver drops a command's future at its next
//! await; these are the places a change in the middle of an external step is not dropped at.

use std::path::Path;
use std::sync::atomic::Ordering;

use super::*;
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

/// The wait for a rescue system opened a connection first and asked later, so a run cancelled before
/// the wait still knocked on the server (and, on an open port, went on to copy and format). A
/// listener on a local port stands for the server: a cancelled run gives up without connecting.
#[test]
fn rf31_a_cancelled_run_waits_for_no_port_and_opens_no_connection() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    {
        let (_run, _entered) = cancelled_run();
        let e = wait_port("127.0.0.1", port, "SSH", Secs::new(60)).expect_err("a cancelled run");
        assert!(format!("{e:#}").contains("cancelled"), "{e:#}");
    }
    assert!(
        matches!(
            listener.accept(),
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock
        ),
        "a connection was opened for a run that was told to stop"
    );
    // a run that goes on connects at once
    let (_run, _entered) = crate::ctx::begin(crate::Io::new(std::io::sink(), std::io::sink()));
    wait_port("127.0.0.1", port, "SSH", Secs::new(60)).expect("an open port");
    assert!(listener.accept().is_ok(), "the connection of the wait");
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

/// A port nobody listens on: every try is refused at once.
fn closed_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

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

// ---- X-DELTA-STRUCT-KIT-5: the waits look at the flag --------------------------------------------------

/// The wait for a node's health (ten minutes at most) looked at no flag: a run stopped before it
/// began knocked on the node, and one stopped meanwhile waited out its rounds. A listener on a local
/// port stands for the node: a stopped run opens no connection and ends at once with the stop. The
/// old wait sent its request, and the node never answers: the test gives it five seconds, not ten
/// minutes.
#[tokio::test]
async fn x_delta_struct_kit_5_a_stopped_run_waits_for_no_health_and_opens_no_connection() {
    azinit::util::install_crypto_provider();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (_run, _entered) = cancelled_run();
    let url = format!("http://127.0.0.1:{port}/health");
    let e = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        wait_health_at(&url, None, 600),
    )
    .await
    .expect("a stopped run waited for the node's health")
    .expect_err("a stopped run");
    assert!(crate::ctx::was_cancelled(&e), "{e:#}");
    assert!(
        matches!(
            listener.accept(),
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock
        ),
        "a connection was opened for a run that was told to stop"
    );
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
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &[], |ctl| async move {
        ctl.apply_schema().await.unwrap();
        for sql in [
            "insert into blocks(id, name, endpoint, box_pubkey, created_at) values(1, 'b1', 'e', 'k', 1)",
            "insert into nodes(block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at) values(1, 0, 'n1', 's', 'b', 'a:1', 'http://n1', 1)",
        ] {
            ctl.client.execute(sql, vec![]).await.unwrap();
        }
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

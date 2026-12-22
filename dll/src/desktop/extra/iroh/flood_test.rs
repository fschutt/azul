//! Peers that send too much, too slowly, from many addresses, that never read, that come and go: what they fill stays under the limits
//! (`limits.rs`), and somebody who behaves is served all the same. And a peer that is thrown out: nothing more of it, nothing more to it. The ones
//! that mean harm are bare iroh endpoints, which do what no engine does.

use std::{net::UdpSocket, time::Duration};

use azul_css::AzString;

use super::*;

const ALPN: &str = "azul/iroh-flood-test/1";
/// The largest frame of the phone companion and of a review with others.
const FRAME: usize = 256 * 1024;
const WAIT: Duration = Duration::from_secs(30);

fn engine_of(max_frame: usize) -> Engine {
    let config = IrohConfig::create(AzString::from_const_str(ALPN))
        .with_relay_mode(IrohRelayMode::Disabled)
        .with_local_discovery(false)
        .with_max_frame_bytes(u32::try_from(max_frame).unwrap());
    Engine::bind(&config).expect("an endpoint without a relay binds")
}

fn until(what: &str, mut is_so: impl FnMut() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !is_so() {
        assert!(Instant::now() < deadline, "not within 30 s: {what}");
        std::thread::sleep(Duration::from_millis(3));
    }
}

/// The next event that `wanted` picks; the others are thrown away.
fn next(engine: &Engine, what: &str, wanted: impl Fn(&IrohEvent) -> bool) -> IrohEvent {
    let mut found = None;
    until(what, || {
        while let Some(event) = engine.recv() {
            if wanted(&event) {
                found = Some(event);
                return true;
            }
        }
        false
    });
    found.unwrap()
}

fn next_of(engine: &Engine, kind: IrohEventKind) -> IrohEvent {
    next(engine, &format!("a {kind:?}"), |event| event.kind == kind)
}

/// Everything until a peer is gone.
fn until_gone(engine: &Engine) -> Vec<IrohEvent> {
    let mut events: Vec<IrohEvent> = Vec::new();
    until("the peer is gone", || {
        while let Some(event) = engine.recv() {
            events.push(event);
            if events.last().unwrap().kind == IrohEventKind::PeerDisconnected {
                return true;
            }
        }
        false
    });
    events
}

/// `guest` dials `host`: the guest's number at the host, the host's number at the guest.
fn join(host: &Engine, guest: &Engine) -> (u64, u64) {
    guest.connect(&ticket_of(host)).expect("the ticket parses");
    let key = guest.endpoint_id();
    let at_host = next(host, "the guest is there", |e| e.kind == IrohEventKind::PeerConnected && e.text.as_str() == key).peer;
    (at_host, next_of(guest, IrohEventKind::PeerConnected).peer)
}

fn ticket_of(host: &Engine) -> String {
    until("the host has an address", || !host.endpoint.addr().is_empty());
    host.ticket()
}

/// The same address by loopback only.
fn near(host: &Engine) -> EndpointAddr {
    let port = host.bound_sockets().iter().find(|s| s.is_ipv4()).expect("an IPv4 socket").port();
    EndpointAddr::new(host.endpoint.id()).with_ip_addr(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
}

/// Somebody with an iroh of his own.
fn stranger() -> Endpoint {
    stranger_with(iroh::endpoint::QuicTransportConfig::default())
}

fn stranger_with(transport: iroh::endpoint::QuicTransportConfig) -> Endpoint {
    let builder = Endpoint::builder(presets::Minimal).alpns(vec![ALPN.as_bytes().to_vec()]).relay_mode(RelayMode::Disabled).transport_config(transport);
    runtime().unwrap().block_on(builder.bind()).expect("it binds")
}

fn dial(from: &Endpoint, to: &Engine) -> Connection {
    let (from, to) = (from.clone(), near(to));
    runtime().unwrap().block_on(async move { tokio::time::timeout(WAIT, from.connect(to, ALPN.as_bytes())).await }).expect("in time").expect("it connects")
}

/// The bytes of one message on the wire.
fn wire(sequence: u64, data: &[u8]) -> Vec<u8> {
    [&sequence.to_le_bytes()[..], &u32::try_from(data.len()).unwrap().to_le_bytes()[..], data].concat()
}

/// What the peers of `engine` hold of it now, bytes: messages and frames.
fn held(engine: &Engine) -> (usize, usize) {
    let peers = lock(&engine.state.peers);
    (peers.values().map(|p| p.room_messages.taken()).sum(), peers.values().map(|p| p.room_frames.taken()).sum())
}

/// What the events and frames that wait for the app really weigh, bytes of payload.
fn weigh(engine: &Engine) -> usize {
    let events: usize = lock(&engine.state.events).iter().map(|w| w.event.data.as_ref().len() + w.event.text.as_str().len()).sum();
    let frames: usize = lock(&engine.state.frames).values().map(|(event, _)| event.data.as_ref().len()).sum();
    events + frames
}

// ---- too much

#[test]
fn a_peer_that_sends_faster_than_the_app_reads_waits_and_loses_nothing() {
    for (count, bytes) in [(12_000u64, 8), (60, FRAME)] {
        let (host, guest) = (engine_of(FRAME), engine_of(FRAME));
        let (guest_at_host, host_at_guest) = join(&host, &guest);
        let message = |i: u64| [&i.to_le_bytes()[..], &vec![7u8; bytes - 8]].concat();
        let sender = &host;
        std::thread::scope(|scope| {
            scope.spawn(move || {
                for i in 0..count {
                    // (what has no room here either is said, and comes again)
                    until("room for the message", || sender.send_message(guest_at_host, &message(i)));
                }
            });
            std::thread::sleep(Duration::from_millis(1_500));
            let size = guest.state.limits.came;
            let taken = lock(&guest.state.peers)[&host_at_guest].room_messages.taken();
            assert!(taken > size.share / 2 && taken <= size.own + size.share, "{taken} bytes wait");
            assert!((lock(&guest.state.events).len() as u64) < count, "not all of them");
            for i in 0..count {
                assert_eq!(next_of(&guest, IrohEventKind::Message).data.as_ref(), &message(i)[..], "{i}");
            }
        });
        assert_eq!(held(&guest), (0, 0));
    }
}

/// More strangers than there are seats, each from an address of its own, send messages and frames that nobody reads, and announce more than they
/// send. What they fill stays under the limits, and a member says his word meanwhile.
#[test]
fn strangers_from_many_addresses_fill_no_more_than_the_limits_and_a_member_is_heard() {
    let (host, member) = (engine_of(FRAME), engine_of(FRAME));
    let limits = host.state.limits;
    let (_, host_at_member) = join(&host, &member);
    let mut strangers = Vec::new();
    for _ in 0..limits.seats + 6 {
        let endpoint = stranger();
        let conn = dial(&endpoint, &host);
        let flood = conn.clone();
        runtime().unwrap().spawn(async move {
            let mut streams = Vec::new();
            for kind in [MESSAGE_STREAM, FRAME_STREAM, MESSAGE_STREAM, FRAME_STREAM, MESSAGE_STREAM] {
                let Ok(Ok(mut stream)) = tokio::time::timeout(Duration::from_secs(2), flood.open_uni()).await else {
                    return;
                };
                let body = match kind {
                    MESSAGE_STREAM => [&[kind][..], &wire(1, &[1u8; 200_000]).repeat(20)[..]].concat(),
                    // a frame that never ends
                    _ => [&[kind][..], &[3u8; 12][..], &[1u8; FRAME - 1000][..]].concat(),
                };
                let _ = tokio::time::timeout(Duration::from_secs(4), stream.write_all(&body)).await;
                streams.push(stream);
            }
            flood.closed().await;
        });
        strangers.push((endpoint, conn));
    }
    let most = 2 * (limits.seats * limits.came.own + limits.came.pool);
    let began = Instant::now();
    let mut seen = 0;
    while began.elapsed() < Duration::from_secs(8) {
        let (messages, frames) = held(&host);
        assert!(messages + frames <= most, "{messages} + {frames} bytes are held");
        assert!(weigh(&host) <= most);
        seen = seen.max(messages);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(seen > limits.came.pool / 2, "the flood did come: {seen}");
    assert!(lock(&host.state.peers).len() <= limits.seats + 1);
    // the room of all is gone, and the member still says a whole frame's worth, and has it answered
    assert!(member.send_message(host_at_member, &vec![9u8; FRAME]));
    until("the member's message is there", || lock(&host.state.events).iter().any(|w| w.event.data.as_ref().first() == Some(&9)));
    // the app throws out whoever is a stranger to it: all they had filled is free
    let own = member.endpoint_id();
    until("the strangers are out", || {
        while let Some(event) = host.recv() {
            if event.kind == IrohEventKind::PeerConnected && event.text.as_str() != own {
                host.disconnect(event.peer);
            }
        }
        host.peer_count() == 1 && held(&host) == (0, 0)
    });
    until("their seats are free", || {
        while host.recv().is_some() {}
        host.state.seats.available_permits() >= limits.seats - 7
    });
    drop(strangers);
}

#[test]
fn frames_nobody_takes_are_held_to_their_room_and_a_new_track_is_heard() {
    let (host, guest) = (engine_of(FRAME), engine_of(FRAME));
    let (guest_at_host, _) = join(&host, &guest);
    let frame = vec![5u8; FRAME];
    for track in 0..60 {
        assert!(host.send_frame(Some(guest_at_host), track, &frame));
    }
    std::thread::sleep(Duration::from_millis(3_000));
    let size = guest.state.limits.came;
    let (_, taken) = held(&guest);
    assert!(taken > size.share / 2 && taken <= size.own + size.share, "{taken} bytes");
    assert!(weigh(&guest) <= taken, "what is counted is no less than what is there");
    while guest.recv().is_some() {}
    // more tracks than are remembered
    let last = 100 + MAX_TRACKS as u32 + 39;
    for track in 100..=last {
        assert!(host.send_frame(Some(guest_at_host), track, b"small"));
        std::thread::sleep(Duration::from_millis(2));
    }
    next(&guest, "the last track is heard", |event| event.kind == IrohEventKind::Frame && event.track == last);
}

/// Nothing is asked of this side by streams of both directions or by datagrams, and nothing of them is kept.
#[test]
fn what_the_engine_never_reads_cannot_be_sent() {
    let host = engine_of(FRAME);
    let endpoint = stranger();
    let conn = dial(&endpoint, &host);
    assert_eq!(conn.max_datagram_size(), None, "no datagrams");
    let opened = runtime().unwrap().block_on(async { tokio::time::timeout(Duration::from_millis(500), conn.open_bi()).await });
    assert!(opened.is_err(), "no stream of both directions");
}

// ---- too slowly

/// Somebody announces and does not send, on every stream he may have; he holds his own share. A member who is as slow as a tap that drips is not cut
/// off, and is heard.
#[test]
fn an_announced_message_that_does_not_come_holds_nobody_up_and_a_slow_member_is_not_cut_off() {
    let host = engine_of(FRAME);
    let (idle, slow) = (stranger(), stranger());
    let (waits, drips) = (dial(&idle, &host), dial(&slow, &host));
    let announced = [&[MESSAGE_STREAM][..], &1u64.to_le_bytes()[..], &(FRAME as u32).to_le_bytes()[..], b"x"].concat();
    let runtime = runtime().unwrap();
    let streams = runtime.block_on(async {
        let mut streams = Vec::new();
        for _ in 0..12 {
            let mut stream = waits.open_uni().await.unwrap();
            stream.write_all(&announced).await.unwrap();
            streams.push(stream);
        }
        streams
    });
    let words = [&[MESSAGE_STREAM][..], &wire(1, b"slowly, but surely")[..]].concat();
    runtime.block_on(async {
        let mut stream = drips.open_uni().await.unwrap();
        for byte in &words {
            stream.write_all(&[*byte]).await.unwrap();
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
    });
    assert_eq!(next_of(&host, IrohEventKind::Message).data.as_ref(), b"slowly, but surely");
    let size = host.state.limits.came;
    assert!(held(&host).0 <= 2 * size.own + size.share, "{:?}", held(&host));
    assert!(waits.close_reason().is_none() && drips.close_reason().is_none());
    drop(streams);
}

/// A thousand beginnings of a connection that nobody goes on with, each from a port of its own. A member connects in the middle of it.
#[test]
fn handshakes_that_are_never_finished_are_few_and_a_member_connects() {
    let host = engine_of(FRAME);
    let port = host.bound_sockets().iter().find(|s| s.is_ipv4()).unwrap().port();
    // the first packets of real connections, caught on their way
    let trap = UdpSocket::bind("127.0.0.1:0").unwrap();
    trap.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    let caught_at = EndpointAddr::new(host.endpoint.id()).with_ip_addr(trap.local_addr().unwrap());
    let caller = stranger();
    for _ in 0..200 {
        let (caller, to) = (caller.clone(), caught_at.clone());
        runtime().unwrap().spawn(async move { tokio::time::timeout(Duration::from_secs(3), caller.connect(to, ALPN.as_bytes())).await.is_ok() });
    }
    let (mut packets, mut packet) = (Vec::new(), [0u8; 2_048]);
    while let Ok((length, _)) = trap.recv_from(&mut packet) {
        // (long header, type Initial)
        if packet[0] & 0xf0 == 0xc0 && packets.len() < 1_000 {
            packets.push(packet[..length].to_vec());
        } else if packets.len() >= 1_000 {
            break;
        }
    }
    assert!(packets.len() > 2 * limits::EASY_GREETING, "{} beginnings", packets.len());
    let sockets: Vec<UdpSocket> = packets
        .iter()
        .map(|packet| {
            let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
            socket.send_to(packet, ("127.0.0.1", port)).unwrap();
            socket
        })
        .collect();
    let mut most = 0;
    let member = engine_of(FRAME);
    member.connect(&ticket_of(&host)).unwrap();
    until("the member is there", || {
        most = most.max(limits::MAX_GREETING - host.state.greeting.available_permits());
        std::iter::from_fn(|| host.recv()).any(|event| event.kind == IrohEventKind::PeerConnected && event.text.as_str() == member.endpoint_id())
    });
    assert!(most <= limits::EASY_GREETING + 2, "{most} at once, without a proof of the address");
    until("they are given up", || {
        while host.recv().is_some() {}
        host.state.greeting.available_permits() == limits::MAX_GREETING
    });
    drop(sockets);
}

// ---- who comes and goes, who does not read

#[test]
fn whoever_comes_and_goes_all_the_time_leaves_no_pile() {
    let host = engine_of(FRAME);
    let endpoint = stranger();
    let (mut in_all, reason) = (0, [b'x'; 900]);
    for _ in 0..200 {
        let (from, to) = (endpoint.clone(), near(&host));
        let conn = runtime().unwrap().block_on(async move { tokio::time::timeout(Duration::from_millis(500), from.connect(to, ALPN.as_bytes())).await });
        if let Ok(Ok(conn)) = conn {
            in_all += 1;
            conn.close(VarInt::from_u32(7), &reason);
        }
    }
    std::thread::sleep(Duration::from_millis(500));
    let waiting = lock(&host.state.events).len();
    assert!(in_all > host.state.limits.seats, "{in_all} came");
    assert!(waiting <= 1 + 2 * host.state.limits.seats + MAX_STRANGER_NEWS, "{waiting} events wait");
    // and the app that looks at last sees a member
    let member = engine_of(FRAME);
    until("there are seats again", || {
        while host.recv().is_some() {}
        host.state.seats.available_permits() == host.state.limits.seats
    });
    join(&host, &member);
}

#[test]
fn a_peer_that_does_not_read_is_not_written_to_without_end() {
    let host = engine_of(FRAME);
    let endpoint = stranger();
    let _deaf = dial(&endpoint, &host);
    let peer = next_of(&host, IrohEventKind::PeerConnected).peer;
    let mut sent = 0usize;
    while host.send_message(peer, &[1u8; 1_000]) {
        sent += 1_000;
        assert!(sent < 1 << 30, "without end");
    }
    let limits = host.state.limits;
    assert!(sent <= limits.goes.own + limits.goes.share + 2 * FRAME + (2 << 20), "{sent}");
    let stats = host.peer_stats(peer);
    assert!(stats.message_bytes_queued as usize <= limits.goes.own + limits.goes.share, "{stats:?}");
    assert!(stats.connected, "slow is no reason to be cut off");
}

/// An app that never reads is gone: nothing of the engine stays behind for the messages it did not take, or for one that never came whole.
#[test]
fn an_engine_that_is_dropped_with_messages_unread_leaves_no_task_behind() {
    let (host, guest) = (engine_of(FRAME), engine_of(FRAME));
    let (guest_at_host, _) = join(&host, &guest);
    for _ in 0..12_000 {
        let _ = host.send_message(guest_at_host, &[1u8; 64]);
    }
    std::thread::sleep(Duration::from_millis(1_000));
    let state = Arc::downgrade(&guest.state);
    drop(guest);
    until("the engine's state is let go of", || state.strong_count() == 0);
}

// ---- the end of a connection

/// The app was busy, the other side has sent and gone: all it had sent is there, more than has room at once, and then the word that it is gone.
#[test]
fn what_had_arrived_when_the_other_side_closed_is_read_by_an_app_that_looks_late() {
    for count in [1u64, 12_000] {
        let (host, guest) = (engine_of(FRAME), engine_of(FRAME));
        let (guest_at_host, _) = join(&host, &guest);
        for i in 0..count {
            until("room for the message", || host.send_message(guest_at_host, &i.to_le_bytes()));
        }
        // (it arrives, as far as there is room, and waits in the transport beyond that)
        std::thread::sleep(Duration::from_millis(1_500));
        assert_eq!(host.peer_stats(guest_at_host).messages_queued, 0, "all of it has left");
        assert!(host.disconnect(guest_at_host));
        until("it is not there any more", || guest.peer_count() == 0);
        let events = until_gone(&guest);
        assert_eq!(events.len() as u64, count + 1);
        for (i, event) in events.iter().take(count as usize).enumerate() {
            assert_eq!((event.kind, event.data.as_ref()), (IrohEventKind::Message, &(i as u64).to_le_bytes()[..]), "{i}");
        }
    }
}

/// An app disconnects a peer to be rid of it: what goes to everybody does not go to it any more, and nothing of it reaches the app, however long the
/// connection stands for the last word.
#[test]
fn a_peer_that_was_thrown_out_gets_nothing_and_says_nothing_more() {
    let kinds = |engine: &Engine| until_gone(engine).iter().map(|event| event.kind).collect::<Vec<_>>();
    for _ in 0..5 {
        let (host, guest) = (engine_of(FRAME), engine_of(FRAME));
        let (guest_at_host, host_at_guest) = join(&host, &guest);
        // what waits when it is thrown out is not heard either
        assert!(guest.send_message(host_at_guest, b"hello"));
        until("the message is there", || !lock(&host.state.events).is_empty());
        assert!(host.send_message(guest_at_host, b"you are not welcome"));
        assert!(host.disconnect(guest_at_host));
        assert!(!host.send_frame(None, 1, b"sound for everybody"), "nobody is there");
        assert!(!host.send_message(guest_at_host, b"more") && !host.disconnect(guest_at_host));
        assert_eq!(host.peer_count(), 0);
        for _ in 0..20 {
            let _ = guest.send_message(host_at_guest, b"let me in");
            let _ = guest.send_frame(None, 2, b"noise");
        }
        assert_eq!(kinds(&host), vec![IrohEventKind::PeerDisconnected]);
        assert_eq!(kinds(&guest), vec![IrohEventKind::Message, IrohEventKind::PeerDisconnected]);
    }
}

/// What was meant for it and still waits when it is thrown out stays here: only the word of why goes, and no word when there is none.
#[test]
fn what_still_waits_for_a_peer_that_is_thrown_out_is_not_sent() {
    for word in [Some(&b"you are out"[..]), None] {
        let host = engine_of(FRAME);
        let little = iroh::endpoint::QuicTransportConfig::builder().receive_window(VarInt::from_u32(64 * 1024)).build();
        let endpoint = stranger_with(little);
        let conn = dial(&endpoint, &host);
        let peer = next_of(&host, IrohEventKind::PeerConnected).peer;
        // (it does not read yet, and takes 64 KiB: all the rest stands in line)
        for i in 0..16u8 {
            assert!(host.send_message(peer, &vec![i; FRAME]));
            assert!(host.send_frame(Some(peer), u32::from(i), &vec![i; FRAME]));
        }
        std::thread::sleep(Duration::from_millis(300));
        if let Some(word) = word {
            assert!(host.send_message(peer, word));
        }
        assert!(host.disconnect(peer));
        // now it reads as fast as it can
        let (whole, words) = runtime().unwrap().block_on(async {
            let (mut whole, mut words) = (0, Vec::new());
            while let Ok(mut stream) = conn.accept_uni().await {
                if let Ok(bytes) = stream.read_to_end(64 << 20).await {
                    let is_word = bytes.len() < 100;
                    whole += usize::from(!is_word);
                    words.extend(is_word.then(|| bytes.get(13..).unwrap_or(b"a stream with nothing on it").to_vec()));
                }
            }
            (whole, words)
        });
        assert_eq!(words, word.map(<[u8]>::to_vec).into_iter().collect::<Vec<_>>());
        assert_eq!(whole, 0, "nothing of what waited came whole");
    }
}

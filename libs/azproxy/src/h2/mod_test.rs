use super::*;

/// The far side of a connection: it writes frames and reads the ones that come.
struct Client {
    talk: Connection,
    /// The table of the headers that come.
    reader: Reader,
}

#[derive(Debug, PartialEq, Eq)]
struct Frame {
    kind: u8,
    flags: u8,
    stream: u32,
    payload: Vec<u8>,
}

fn raw(kind: u8, flags: u8, stream: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    frame(&mut out, kind, flags, stream, &[payload]);
    out
}

fn block(fields: &[(&str, &str)]) -> Vec<u8> {
    let mut out = Vec::new();
    fields.iter().for_each(|(name, value)| hpack::field(&mut out, name, value.as_bytes()));
    out
}

fn get(path: &str) -> Vec<u8> {
    block(&[(":method", "GET"), (":scheme", "https"), (":path", path), (":authority", "blog.example")])
}

/// Takes everything that waits to be sent, as a client does that reads.
fn taken(out: &mut Out) -> Vec<u8> {
    let mut all = Vec::new();
    while !out.is_empty() {
        let mut parts = [std::io::IoSlice::new(&[]); out::MOST_PARTS];
        let count = out.parts(&mut parts);
        let now: Vec<u8> = parts[..count].iter().flat_map(|part| part.iter().copied()).collect();
        out.sent(now.len());
        all.extend(now);
    }
    all
}

impl Client {
    fn new() -> Client {
        let mut client = Client { talk: Connection::new(8_192), reader: Reader::default() };
        assert!(client.talk.feed(PREFACE).is_empty());
        client.talk.feed(&raw(kind::SETTINGS, 0, 0, &[]));
        let frames = client.frames();
        assert_eq!(frames.iter().map(|frame| (frame.kind, frame.flags)).collect::<Vec<_>>(), [(kind::SETTINGS, 0), (kind::WINDOW, 0), (kind::SETTINGS, ACK)]);
        client
    }

    fn frames(&mut self) -> Vec<Frame> {
        // As a client that reads: what is made is taken, and more is made.
        let mut bytes = Vec::new();
        loop {
            self.talk.fill();
            if self.talk.out().is_empty() {
                break;
            }
            bytes.extend(taken(self.talk.out()));
        }
        let (mut left, mut found) = (&bytes[..], Vec::new());
        while !left.is_empty() {
            let length = (number(&left[..4]) >> 8) as usize;
            assert!(length <= FRAME_BYTES);
            found.push(Frame { kind: left[3], flags: left[4], stream: number(&left[5..9]), payload: left[9..9 + length].to_vec() });
            left = &left[9 + length..];
        }
        found
    }

    fn ask(&mut self, stream: u32, block: &[u8], ends: bool) -> Vec<Asked> {
        self.talk.feed(&raw(kind::HEADERS, END_HEADERS | if ends { END_STREAM } else { 0 }, stream, block))
    }

    /// The error with which the connection ends after these bytes; 0 for none.
    fn ends(bytes: &[u8]) -> u32 {
        let mut client = Client::new();
        client.talk.feed(bytes);
        let over = client.talk.is_over();
        let last = client.frames().pop();
        last.filter(|frame| over && frame.kind == kind::GOAWAY).map_or(0, |frame| number(&frame.payload[4..]))
    }

    fn read(&mut self, block: &[u8]) -> Vec<(String, String)> {
        self.reader.read(block, 1 << 20).unwrap().unwrap().into_iter().map(|(name, value)| (String::from_utf8(name).unwrap(), String::from_utf8(value).unwrap())).collect()
    }
}

fn wake() -> Box<dyn Fn() + Send + Sync> {
    Box::new(|| {})
}

#[test]
fn a_request_becomes_a_head_and_a_page_becomes_frames() {
    let mut client = Client::new();
    let mut fields = get("/a?b=1");
    fields.extend(block(&[("cookie", "a=1"), ("accept-encoding", "br"), ("cookie", "b=2"), ("priority", "u=1, i"), ("te", "trailers")]));
    let asked = client.ask(1, &fields, true);
    assert_eq!(String::from_utf8_lossy(&asked[0].head), "GET /a?b=1 HTTP/1.1\r\nHost: blog.example\r\naccept-encoding: br\r\npriority: u=1, i\r\nCookie: a=1; b=2\r\n\r\n");
    assert!(!asked[0].body);
    let page: Arc<[u8]> = Arc::from(vec![7u8; 40_000]);
    let mut answer = Vec::new();
    hpack::status(&mut answer, 200);
    client.talk.answer(1, &answer, Some(&page));
    let frames = client.frames();
    assert_eq!(frames.iter().map(|frame| (frame.kind, frame.flags, frame.payload.len())).collect::<Vec<_>>(), [(kind::HEADERS, END_HEADERS, 1), (kind::DATA, 0, 16_384), (kind::DATA, 0, 16_384), (kind::DATA, END_STREAM, 7_232)]);
    assert!(client.talk.is_idle());
    // A 304 has no body, so its headers end it.
    client.ask(3, &get("/a"), true);
    client.talk.answer(3, &answer, None);
    assert_eq!(client.frames()[0].flags, END_HEADERS | END_STREAM);
}

#[test]
fn bytes_that_come_one_by_one_are_the_same_as_all_at_once() {
    let mut all = PREFACE.to_vec();
    all.extend(raw(kind::SETTINGS, 0, 0, &[0, 4, 0, 0, 0, 9]));
    let fields = get("/a");
    all.extend(raw(kind::HEADERS, END_STREAM, 1, &fields[..3]));
    all.extend(raw(kind::CONTINUATION, 0, 1, &fields[3..5]));
    all.extend(raw(kind::CONTINUATION, END_HEADERS, 1, &fields[5..]));
    // With padding and an old priority.
    all.extend(raw(kind::HEADERS, END_STREAM | END_HEADERS | PADDED | WITH_PRIORITY, 3, &[&[2, 0, 0, 0, 0, 9][..], &fields, &[0, 0]].concat()));
    let mut talk = Connection::new(8_192);
    let asked: Vec<Asked> = all.iter().flat_map(|byte| talk.feed(&[*byte])).collect();
    assert_eq!(asked.len(), 2);
    assert_eq!((asked[0].stream, asked[1].stream, &asked[0].head), (1, 3, &asked[1].head));
    let mut other = Connection::new(8_192);
    assert_eq!(other.feed(&all), asked);
}

#[test]
fn an_answer_goes_only_as_far_as_the_client_has_room() {
    let mut client = Client::new();
    client.talk.feed(&raw(kind::SETTINGS, 0, 0, &[0, 4, 0, 0, 0, 10]));
    let page: Arc<[u8]> = Arc::from(&b"0123456789abcdefghij"[..]);
    client.ask(1, &get("/a"), true);
    client.talk.answer(1, &[0x88], Some(&page));
    let sent = |frames: Vec<Frame>| frames.into_iter().filter(|frame| frame.kind == kind::DATA).flat_map(|frame| frame.payload).collect::<Vec<u8>>();
    assert_eq!(sent(client.frames()), b"0123456789");
    assert!(client.frames().is_empty() && client.talk.is_stuck());
    client.talk.feed(&raw(kind::WINDOW, 0, 1, &3u32.to_be_bytes()));
    assert_eq!(sent(client.frames()), b"abc");
    // Smaller settings take room away again, and larger ones give it.
    client.talk.feed(&raw(kind::SETTINGS, 0, 0, &[0, 4, 0, 0, 0, 0]));
    client.talk.feed(&raw(kind::WINDOW, 0, 1, &10u32.to_be_bytes()));
    assert!(sent(client.frames()).is_empty());
    client.talk.feed(&raw(kind::SETTINGS, 0, 0, &[0, 4, 0, 1, 0, 0]));
    assert_eq!(sent(client.frames()), b"defghij");
    assert!(client.talk.is_idle() && !client.talk.is_stuck());
}

#[test]
fn what_is_urgent_goes_first_and_all_share_the_room_of_the_connection() {
    let mut client = Client::new();
    let page: Arc<[u8]> = Arc::from(vec![0u8; 50_000]);
    for (stream, priority) in [(1, "u=5"), (3, "u=0"), (5, "i")] {
        let mut fields = get("/a");
        fields.extend(block(&[("priority", priority)]));
        client.ask(stream, &fields, true);
        client.talk.answer(stream, &[0x88], Some(&page));
    }
    let mut order: Vec<u32> = client.frames().iter().chain(&client.frames()).filter(|frame| frame.kind == kind::DATA).map(|frame| frame.stream).collect();
    order.dedup();
    assert_eq!(order, [3, 5], "65,535 bytes for all of them: the urgent page and a part of the next");
}

#[test]
fn a_body_goes_to_the_thread_and_its_answer_comes_back() {
    let mut client = Client::new();
    let mut fields = block(&[(":method", "POST"), (":scheme", "https"), (":path", "/form"), (":authority", "blog.example")]);
    let open = fields.clone();
    fields.extend(block(&[("content-length", "10")]));
    let asked = client.ask(1, &fields, false).pop().unwrap();
    assert!(asked.body && String::from_utf8_lossy(&asked.head).contains("Content-Length: 10\r\n"));
    let pipe = Pipe::new(asked.head.clone(), true, wake(), Box::new(()));
    client.talk.answer_by(1, Arc::clone(&pipe), false);
    client.talk.feed(&raw(kind::DATA, 0, 1, b"01234"));
    client.talk.feed(&raw(kind::DATA, END_STREAM | PADDED, 1, b"\x0256789\0\0"));
    let mut got = vec![0u8; 4_096];
    let mut all = Vec::new();
    while !all.ends_with(b"0123456789") {
        let count = pipe.read_by(&mut got, std::time::Instant::now() + std::time::Duration::from_secs(5)).unwrap();
        all.extend_from_slice(&got[..count]);
    }
    assert!(all.starts_with(&asked.head));
    pipe.write(b"HTTP/1.1 201 Created\r\nX-A: b\r\nContent-Length: 2\r\nConnection: close\r\n\r\no", std::time::Duration::from_secs(5)).unwrap();
    let frames = client.frames();
    let head = client.read(&frames[0].payload);
    assert_eq!(head, [(":status".to_string(), "201".to_string()), ("x-a".to_string(), "b".to_string()), ("content-length".to_string(), "2".to_string())]);
    assert_eq!((frames[1].payload.as_slice(), frames[1].flags), (&b"o"[..], 0));
    pipe.write(b"k", std::time::Duration::from_secs(5)).unwrap();
    pipe.finish();
    let last = client.frames();
    assert_eq!((last[0].payload.as_slice(), last[0].flags), (&b"k"[..], END_STREAM));
    // Without a length the thread reads chunks.
    let asked = client.ask(3, &open, false).pop().unwrap();
    assert!(String::from_utf8_lossy(&asked.head).contains("Transfer-Encoding: chunked\r\n"));
    let pipe = Pipe::new(Vec::new(), true, wake(), Box::new(()));
    client.talk.answer_by(3, Arc::clone(&pipe), false);
    client.talk.feed(&raw(kind::DATA, END_STREAM, 3, b"hello"));
    let count = pipe.read_by(&mut got, std::time::Instant::now()).unwrap();
    assert_eq!(&got[..count], b"5\r\nhello\r\n0\r\n\r\n");
}

#[test]
fn a_body_right_behind_the_headers_is_not_lost() {
    let post = block(&[(":method", "POST"), (":scheme", "https"), (":path", "/form"), (":authority", "blog.example")]);
    for (with, want) in [(block(&[("content-length", "5")]), &b"hello"[..]), (Vec::new(), &b"5\r\nhello\r\n0\r\n\r\n"[..])] {
        let mut client = Client::new();
        let fields = [post.clone(), with].concat();
        // All in one piece, as a browser sends it: nobody can have said who answers before the body is there.
        let asked = client.talk.feed(&[raw(kind::HEADERS, END_HEADERS, 1, &fields), raw(kind::DATA, 0, 1, b"he"), raw(kind::DATA, END_STREAM, 1, b"llo")].concat()).pop().unwrap();
        assert!(asked.body);
        let pipe = Pipe::new(Vec::new(), asked.body, wake(), Box::new(()));
        client.talk.answer_by(1, Arc::clone(&pipe), false);
        let mut got = vec![0u8; 100];
        let mut all = Vec::new();
        while let Ok(count @ 1..) = pipe.read_by(&mut got, std::time::Instant::now()) {
            all.extend_from_slice(&got[..count]);
        }
        assert_eq!(String::from_utf8_lossy(&all).replace("2\r\nhe\r\n3\r\nllo\r\n", "5\r\nhello\r\n").as_bytes(), want);
        assert_eq!(pipe.read_by(&mut got, std::time::Instant::now()).unwrap(), 0, "the body has an end");
    }
}

#[test]
fn a_body_that_nobody_reads_gives_its_room_back() {
    let post = block(&[(":method", "POST"), (":scheme", "https"), (":path", "/form"), (":authority", "blog.example")]);
    let mut client = Client::new();
    let piece = vec![1u8; FRAME_BYTES];
    // Many times what the connection has room for, in requests whose answer comes before the body is read.
    for n in 0..60u32 {
        let stream = n * 2 + 1;
        let asked = client.ask(stream, &post, false).pop().unwrap();
        let pipe = Pipe::new(asked.head, true, wake(), Box::new(()));
        client.talk.answer_by(stream, Arc::clone(&pipe), false);
        for _ in 0..4 {
            client.talk.feed(&raw(kind::DATA, 0, stream, &piece));
        }
        pipe.write(b"HTTP/1.1 403 No\r\nContent-Length: 0\r\n\r\n", std::time::Duration::ZERO).unwrap();
        pipe.finish();
        client.frames();
        assert!(!client.talk.is_over(), "request {n}");
    }
}

#[test]
fn the_client_hears_of_room_as_the_thread_reads() {
    let mut client = Client::new();
    let asked = client.ask(1, &block(&[(":method", "POST"), (":scheme", "https"), (":path", "/"), (":authority", "a")]), false).pop().unwrap();
    let pipe = Pipe::new(asked.head, true, wake(), Box::new(()));
    client.talk.answer_by(1, Arc::clone(&pipe), false);
    let piece = vec![1u8; FRAME_BYTES];
    for _ in 0..16 {
        client.talk.feed(&raw(kind::DATA, 0, 1, &piece));
    }
    assert!(client.frames().is_empty(), "nothing was read yet");
    let mut buffer = vec![0u8; 100_000];
    while pipe.read_by(&mut buffer, std::time::Instant::now()).is_ok() {}
    let windows: Vec<(u32, u32)> = client.frames().iter().map(|frame| (frame.stream, number(&frame.payload))).collect();
    assert_eq!(windows, [(1, 16 * 16_384), (0, 16 * 16_384)], "all of the body, and no mark of a chunk");
    // More than the room is an error of the stream, and the thread hears of it.
    for _ in 0..17 {
        client.talk.feed(&raw(kind::DATA, 0, 1, &piece));
    }
    assert!(client.frames().iter().any(|frame| frame.kind == kind::RESET && number(&frame.payload) == Why::FlowControl as u32));
    assert!(pipe.write(b"x", std::time::Duration::ZERO).is_err());
}

#[test]
fn a_request_that_breaks_a_rule_is_refused_and_the_connection_goes_on() {
    let host = (":authority", "blog.example");
    let (method, scheme, path) = ((":method", "GET"), (":scheme", "https"), (":path", "/"));
    for (at, fields) in [
        vec![method, scheme, host],
        vec![method, path, host],
        vec![method, scheme, path],
        vec![method, method, scheme, path, host],
        vec![scheme, path, host],
        vec![method, scheme, path, host, (":status", "200")],
        vec![method, scheme, path, ("a", "b"), host],
        vec![method, scheme, path, host, ("connection", "close")],
        vec![method, scheme, path, host, ("transfer-encoding", "chunked")],
        vec![method, scheme, path, host, ("te", "gzip")],
        vec![method, scheme, path, host, ("a b", "c")],
        vec![method, scheme, path, host, ("a", "b\r\nc: d")],
        vec![method, scheme, path, host, ("host", "other.example")],
        vec![method, scheme, path, host, ("content-length", "5")],
        vec![method, scheme, path, host, ("content-length", "x")],
        vec![method, scheme, (":path", "/a b"), host],
        vec![method, scheme, (":path", "/ HTTP/1.1\r\nX: y"), host],
        vec![(":method", "CONNECT"), scheme, path, host],
        vec![(":method", "get"), scheme, path, host],
    ]
    .into_iter()
    .enumerate()
    {
        let mut client = Client::new();
        assert!(client.ask(1, &block(&fields), true).is_empty(), "{at}: {fields:?}");
        let frames = client.frames();
        assert_eq!((frames[0].kind, number(&frames[0].payload)), (kind::RESET, Why::Protocol as u32), "{at}");
        assert_eq!(client.ask(3, &get("/"), true).len(), 1, "{at}");
    }
    // Capital letters in a name: `field` writes small ones, so this one is written by hand.
    let mut client = Client::new();
    let mut fields = get("/");
    fields.extend_from_slice(b"\x00\x01A\x01b");
    assert!(client.ask(1, &fields, true).is_empty());
}

#[test]
fn a_client_that_breaks_the_connection_hears_why() {
    let window = |stream: u32, more: u32| raw(kind::WINDOW, 0, stream, &more.to_be_bytes());
    for (at, (bytes, why)) in [
        (raw(kind::DATA, 0, 0, b"x"), Why::Protocol),
        (raw(kind::DATA, 0, 1, b"x"), Why::Protocol),
        (raw(kind::HEADERS, END_HEADERS, 2, &get("/")), Why::Protocol),
        (raw(kind::HEADERS, END_HEADERS, 0, &get("/")), Why::Protocol),
        (raw(kind::HEADERS, END_HEADERS, 1, &[0x80]), Why::Compression),
        (raw(kind::HEADERS, END_HEADERS | PADDED, 1, &[9, 0x82]), Why::Protocol),
        ([raw(kind::HEADERS, 0, 1, &get("/")), raw(kind::PING, 0, 0, &[0; 8])].concat(), Why::Protocol),
        ([raw(kind::HEADERS, 0, 1, &get("/")), raw(kind::CONTINUATION, END_HEADERS, 3, &[])].concat(), Why::Protocol),
        (raw(kind::CONTINUATION, END_HEADERS, 1, &get("/")), Why::Protocol),
        (raw(kind::SETTINGS, 0, 1, &[]), Why::Protocol),
        (raw(kind::SETTINGS, 0, 0, &[0; 5]), Why::FrameSize),
        (raw(kind::SETTINGS, ACK, 0, &[0; 6]), Why::FrameSize),
        (raw(kind::SETTINGS, 0, 0, &[0, 4, 255, 255, 255, 255]), Why::FlowControl),
        (raw(kind::PING, 0, 0, &[0; 7]), Why::FrameSize),
        (window(0, 0), Why::Protocol),
        (window(0, 0x7fff_ffff), Why::FlowControl),
        (window(1, 5), Why::Protocol),
        (raw(kind::RESET, 0, 1, &[0; 4]), Why::Protocol),
        (raw(kind::PUSH, 0, 1, &[0; 4]), Why::Protocol),
        ([[0, 0x40, 1, 0, 0, 0, 0, 0, 1].to_vec(), vec![0; 0x4001]].concat(), Why::FrameSize),
        ([raw(kind::HEADERS, END_HEADERS | END_STREAM, 1, &get("/")), raw(kind::HEADERS, END_HEADERS | END_STREAM, 1, &get("/"))].concat(), Why::StreamClosed),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(Client::ends(&bytes), why as u32, "{at}: {why:?}");
    }
    let mut talk = Connection::new(8_192);
    talk.feed(b"GET / HTTP/1.1\r\n\r\n");
    assert!(talk.is_over());
}

#[test]
fn a_client_that_only_makes_work_is_told_to_calm_down() {
    let calm = Why::CalmDown as u32;
    // Begun and given up at once.
    let mut rapid = Vec::new();
    for n in 0..400u32 {
        rapid.extend(raw(kind::HEADERS, END_HEADERS | END_STREAM, n * 2 + 1, &get("/")));
        rapid.extend(raw(kind::RESET, 0, n * 2 + 1, &8u32.to_be_bytes()));
    }
    assert_eq!(Client::ends(&rapid), calm);
    // The server is made to give them up.
    let mut forced = Vec::new();
    for n in 0..400u32 {
        forced.extend(raw(kind::HEADERS, END_HEADERS | END_STREAM, n * 2 + 1, &get("/")));
        forced.extend(raw(kind::WINDOW, 0, n * 2 + 1, &0u32.to_be_bytes()));
    }
    assert_eq!(Client::ends(&forced), calm);
    // What is given up in the same breath is asked of nobody.
    let mut client = Client::new();
    let mut both = raw(kind::HEADERS, END_HEADERS | END_STREAM, 1, &get("/a"));
    both.extend(raw(kind::RESET, 0, 1, &8u32.to_be_bytes()));
    both.extend(raw(kind::HEADERS, END_HEADERS | END_STREAM, 3, &get("/b")));
    assert_eq!(client.talk.feed(&both).iter().map(|one| one.stream).collect::<Vec<_>>(), [3]);
    let many = |bytes: Vec<u8>, count: usize| bytes.repeat(count);
    assert_eq!(Client::ends(&many(raw(kind::PING, 0, 0, &[0; 8]), 1_000)), calm);
    assert_eq!(Client::ends(&many(raw(kind::SETTINGS, 0, 0, &[]), 1_000)), calm);
    assert_eq!(Client::ends(&many(raw(kind::PRIORITY, 0, 1, &[0; 5]), 1_000)), calm);
    assert_eq!(Client::ends(&many(raw(99, 0, 1, &[]), 1_000)), calm);
    // Headers without an end.
    let mut endless = raw(kind::HEADERS, 0, 1, &[]);
    endless.extend(many(raw(kind::CONTINUATION, 0, 1, &[0u8; 1_000]), 30));
    assert_eq!(Client::ends(&endless), calm);
    let mut empty = raw(kind::HEADERS, 0, 1, &[]);
    empty.extend(raw(kind::CONTINUATION, 0, 1, &[]));
    assert_eq!(Client::ends(&empty), calm);
    // A few of each are what a browser does.
    assert_eq!(Client::ends(&many(raw(kind::PING, 0, 0, &[0; 8]), 20)), 0);
}

#[test]
fn a_hundred_requests_at_once_and_no_more_also_when_the_client_gives_them_up() {
    let mut client = Client::new();
    let pipes: Vec<Arc<Pipe>> = (0..MOST_STREAMS as u32)
        .map(|n| {
            let asked = client.ask(n * 2 + 1, &get("/slow"), true).pop().unwrap();
            let pipe = Pipe::new(asked.head, false, wake(), Box::new(()));
            client.talk.answer_by(asked.stream, Arc::clone(&pipe), false);
            pipe
        })
        .collect();
    let refused = |client: &mut Client, stream: u32| {
        assert!(client.ask(stream, &get("/"), true).is_empty());
        let last = client.frames().pop().unwrap();
        (last.kind, last.stream, number(&last.payload)) == (kind::RESET, stream, Why::Refused as u32)
    };
    assert!(refused(&mut client, 1_001));
    for n in 0..10 {
        client.talk.feed(&raw(kind::RESET, 0, n * 2 + 1, &8u32.to_be_bytes()));
    }
    assert!(refused(&mut client, 1_003), "the threads still work for the ones that were given up");
    pipes.iter().take(10).for_each(|pipe| pipe.finish());
    assert_eq!(client.ask(1_005, &get("/"), true).len(), 1);
    // A client that goes takes its requests with it.
    drop(client);
    assert!(pipes[50].write(b"x", std::time::Duration::ZERO).is_err());
}

#[test]
fn a_list_of_headers_that_is_too_long_is_a_431_and_the_next_request_is_read() {
    let mut client = Client::new();
    let mut fields = get("/");
    fields.extend(block(&[("x-long", &"a".repeat(9_000))]));
    assert!(client.ask(1, &fields, true).is_empty());
    let frames = client.frames();
    assert_eq!(client.read(&frames[0].payload)[0].1, "431");
    assert_eq!(client.ask(3, &get("/"), true).len(), 1);
}

/// Each of them costs a client a few bytes and the server the reading of a list that it throws away.
#[test]
fn a_client_that_sends_nothing_but_lists_over_the_cap_is_told_to_calm_down() {
    let long = [get("/"), block(&[("x-long", &"a".repeat(9_000))])].concat();
    let lists = |count: u32| -> Vec<u8> { (0..count).flat_map(|n| raw(kind::HEADERS, END_HEADERS | END_STREAM, n * 2 + 1, &long)).collect() };
    assert_eq!(Client::ends(&lists(1_000)), Why::CalmDown as u32);
    assert_eq!(Client::ends(&lists(30)), 0, "a browser with too many cookies asks for a page and its parts");
    // The same behind bodies.
    let trailers: Vec<u8> = (0..100u32)
        .flat_map(|n| [raw(kind::HEADERS, END_HEADERS, n * 2 + 1, &block(&[(":method", "POST"), (":scheme", "https"), (":path", "/"), (":authority", "blog.example")])), raw(kind::HEADERS, END_HEADERS | END_STREAM, n * 2 + 1, &long)].concat())
        .collect();
    assert_eq!(Client::ends(&trailers), Why::CalmDown as u32);
}

/// The Cookie header may come in crumbs, which are joined: they count as the lines that they are, before they are joined.
#[test]
fn crumbs_of_a_cookie_over_the_cap_are_a_431() {
    let mut client = Client::new();
    let crumbs: Vec<u8> = [get("/")].into_iter().chain((0..400).map(|n| block(&[("cookie", &format!("a{n}=1"))]))).flatten().collect();
    assert!(crumbs.len() < 8_192, "small on the wire");
    assert!(client.ask(1, &crumbs, true).is_empty());
    let frames = client.frames();
    assert_eq!(client.read(&frames[0].payload)[0].1, "431");
    let few: Vec<u8> = [get("/")].into_iter().chain((0..40).map(|n| block(&[("cookie", &format!("a{n}=1"))]))).flatten().collect();
    assert_eq!(client.ask(3, &few, true).len(), 1);
}

#[test]
fn a_connection_that_closes_ends_what_is_on_and_takes_nothing_new() {
    let mut client = Client::new();
    client.ask(1, &get("/"), true);
    client.talk.close();
    assert!(!client.talk.is_over());
    assert!(client.ask(3, &get("/"), true).is_empty());
    client.talk.answer(1, &[0x88], None);
    let kinds: Vec<(u8, u32)> = client.frames().iter().map(|frame| (frame.kind, frame.stream)).collect();
    assert_eq!(kinds, [(kind::GOAWAY, 0), (kind::RESET, 3), (kind::HEADERS, 1)]);
    assert!(client.talk.is_over());
}

/// No bytes stop it, whatever they are.
#[test]
fn noise_ends_a_connection_and_never_the_program() {
    let mut seed = 11u64;
    let mut random = || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as u32
    };
    for _ in 0..3_000 {
        let mut client = Client::new();
        for _ in 0..12 {
            let payload: Vec<u8> = match random() % 3 {
                0 => get("/"),
                1 => (0..random() % 40).map(|_| (random() & 0xff) as u8).collect(),
                _ => vec![0, 4, 0, 0, 0, (random() & 0xff) as u8],
            };
            let stream = random() % 8;
            for asked in client.talk.feed(&raw((random() % 11) as u8, (random() & 0x2d) as u8, stream, &payload)) {
                if random() % 2 == 0 {
                    client.talk.answer(asked.stream, &[0x88], Some(&Arc::from(&b"page"[..])));
                } else {
                    client.talk.answer_by(asked.stream, Pipe::new(asked.head, asked.body, wake(), Box::new(())), false);
                }
            }
            client.talk.fill();
        }
    }
}

/// A page that is asked for beside a download comes at once, and of twenty pictures none stands still until the ones before it are done.
#[test]
fn answers_of_the_same_urgency_take_turns_and_the_urgent_one_goes_first() {
    let mut client = Client::new();
    client.talk.feed(&raw(kind::WINDOW, 0, 0, &(16u32 << 20).to_be_bytes()));
    client.talk.feed(&raw(kind::SETTINGS, 0, 0, &[&[0, 4][..], &(16u32 << 20).to_be_bytes()].concat()));
    let page: Arc<[u8]> = Arc::from(vec![7u8; 10 * FRAME_BYTES]);
    let mut answer = Vec::new();
    hpack::status(&mut answer, 200);
    for stream in [1, 3, 5] {
        client.ask(stream, &get("/picture"), true);
        client.talk.answer(stream, &answer, Some(&page));
    }
    let data = |frames: Vec<Frame>| frames.into_iter().filter(|frame| frame.kind == kind::DATA).map(|frame| frame.stream).collect::<Vec<_>>();
    let order = data(client.frames());
    assert_eq!(order.len(), 30);
    assert!(order.chunks(3).all(|round| { let mut round = round.to_vec(); round.sort_unstable(); round == [1, 3, 5] }), "{order:?}");
    // One that comes later, and is wanted sooner.
    client.ask(7, &get("/picture"), true);
    client.talk.answer(7, &answer, Some(&page));
    client.talk.fill();
    taken(client.talk.out());
    let mut fields = get("/page");
    fields.extend(block(&[("priority", "u=0")]));
    client.ask(9, &fields, true);
    client.talk.answer(9, &answer, Some(&page));
    let order = data(client.frames());
    assert!(order[..10].iter().all(|stream| *stream == 9) && order[10..].iter().all(|stream| *stream == 7), "{order:?}");
}

/// A client that reads nothing has one frame made for it, and not a page.
#[test]
fn little_is_made_before_a_client_has_taken_what_was_made() {
    let mut client = Client::new();
    client.talk.feed(&raw(kind::WINDOW, 0, 0, &(16u32 << 20).to_be_bytes()));
    client.talk.feed(&raw(kind::SETTINGS, 0, 0, &[&[0, 4][..], &(16u32 << 20).to_be_bytes()].concat()));
    let page: Arc<[u8]> = Arc::from(vec![7u8; 1 << 20]);
    let mut answer = Vec::new();
    hpack::status(&mut answer, 200);
    for n in 0..50 {
        client.ask(n * 2 + 1, &get("/large"), true);
        client.talk.answer(n * 2 + 1, &answer, Some(&page));
    }
    for _ in 0..10 {
        client.talk.fill();
    }
    assert!(client.talk.out().len() < 40_000, "{} bytes", client.talk.out().len());
}

/// What a thread did not end is ended by nobody else: a page without a length would look whole.
#[test]
fn an_answer_that_breaks_off_is_reset_and_never_ends_as_if_it_were_whole() {
    for (what, head) in [("without a length", "HTTP/1.1 200 OK\r\n\r\n"), ("with one", "HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n")] {
        let mut client = Client::new();
        let asked = client.ask(1, &get("/page"), true).pop().unwrap();
        let pipe = Pipe::new(asked.head, false, wake(), Box::new(()));
        client.talk.answer_by(1, Arc::clone(&pipe), false);
        pipe.write(format!("{head}<html>half").as_bytes(), std::time::Duration::ZERO).unwrap();
        pipe.break_off();
        // A clean end that comes after it changes nothing.
        pipe.finish();
        let frames = client.frames();
        assert!(frames.iter().any(|frame| frame.kind == kind::DATA && frame.payload == b"<html>half" && frame.flags & END_STREAM == 0), "{what}: {frames:?}");
        assert!(frames.last().is_some_and(|frame| frame.kind == kind::RESET), "{what}: {frames:?}");
    }
}

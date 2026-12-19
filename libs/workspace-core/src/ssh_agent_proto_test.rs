use super::*;

fn body(kind: u8, fields: &[&[u8]]) -> Vec<u8> {
    let mut out = vec![kind];
    for f in fields {
        put_string(&mut out, f);
    }
    out
}

fn sign_in_data(session: &[u8], user: &str, key: &[u8]) -> Vec<u8> {
    let mut d = Vec::new();
    put_string(&mut d, session);
    d.push(50);
    put_string(&mut d, user.as_bytes());
    put_string(&mut d, b"ssh-connection");
    put_string(&mut d, b"publickey");
    d.push(1);
    put_string(&mut d, b"ssh-ed25519");
    put_string(&mut d, key);
    put_string(&mut d, b"signature-follows-in-the-real-request");
    d
}

#[test]
fn requests_are_read_and_adds_are_refused() {
    assert_eq!(parse(&[REQUEST_IDENTITIES]), Ok(Request::Identities));
    let mut sign = body(SIGN_REQUEST, &[b"blob", b"data"]);
    sign.extend_from_slice(&4u32.to_be_bytes());
    assert_eq!(parse(&sign), Ok(Request::Sign { key: b"blob".to_vec(), data: b"data".to_vec(), flags: 4 }));
    // add identity, remove all, lock, add constrained: refused whatever follows
    for kind in [17u8, 19, 22, 25] {
        assert_eq!(parse(&body(kind, &[b"anything"])), Ok(Request::Refused(kind)));
    }
    assert_eq!(parse(&[99]), Ok(Request::Unknown(99)));
    assert_eq!(parse(&body(EXTENSION, &[b"query"])), Ok(Request::Query));
    assert_eq!(parse(&body(EXTENSION, &[b"other@example.com"])), Ok(Request::UnknownExtension("other@example.com".into())));
    // a sign request that ends inside its data
    let mut short = vec![SIGN_REQUEST];
    short.extend_from_slice(&100u32.to_be_bytes());
    short.extend_from_slice(b"abc");
    assert_eq!(parse(&short), Err(FrameError::Short));
    assert_eq!(parse(&[]), Err(FrameError::Short));
}

#[test]
fn the_length_is_capped() {
    assert_eq!(frame_len(0u32.to_be_bytes()), Err(FrameError::TooLong));
    assert_eq!(frame_len(u32::try_from(MAX_MESSAGE).unwrap().to_be_bytes()), Ok(MAX_MESSAGE));
    assert_eq!(frame_len(u32::try_from(MAX_MESSAGE + 1).unwrap().to_be_bytes()), Err(FrameError::TooLong));
    assert_eq!(frame_len(u32::MAX.to_be_bytes()), Err(FrameError::TooLong));
}

#[test]
fn answers_have_their_frames() {
    assert_eq!(failure(), vec![0, 0, 0, 1, FAILURE]);
    assert_eq!(success(), vec![0, 0, 0, 1, SUCCESS]);
    let list = identities_answer(&[(b"k1".to_vec(), "one".into()), (b"k2".to_vec(), "two".into())]);
    let len = frame_len([list[0], list[1], list[2], list[3]]).unwrap();
    assert_eq!(len, list.len() - 4);
    let mut r = Reader::new(&list[4..]);
    assert_eq!(r.u8(), Some(IDENTITIES_ANSWER));
    assert_eq!(r.u32(), Some(2));
    assert_eq!((r.string(), r.string(), r.string(), r.string()), (Some(&b"k1"[..]), Some(&b"one"[..]), Some(&b"k2"[..]), Some(&b"two"[..])));
    assert!(r.is_empty());
    let signed = sign_answer(b"sig");
    assert_eq!(&signed[4..], &[SIGN_RESPONSE, 0, 0, 0, 3, b's', b'i', b'g'][..]);
    let q = query_answer();
    assert!(q.windows(SESSION_BIND.len()).any(|w| w == SESSION_BIND.as_bytes()));
}

#[test]
fn the_purpose_is_read_from_the_data() {
    let data = sign_in_data(b"session-1", "root", b"keyblob");
    assert_eq!(purpose(&data), Purpose::SignIn { session_id: b"session-1".to_vec(), user: "root".into(), key: b"keyblob".to_vec() });
    let mut sshsig = b"SSHSIG".to_vec();
    put_string(&mut sshsig, b"git");
    put_string(&mut sshsig, b"");
    put_string(&mut sshsig, b"sha512");
    put_string(&mut sshsig, &[7; 64]);
    assert_eq!(purpose(&sshsig), Purpose::File { namespace: "git".into() });
    assert_eq!(purpose(b"random bytes"), Purpose::Unknown);
    // a user name with control characters is shown without them
    let data = sign_in_data(b"s", "ro\u{1b}[31mot", b"k");
    assert!(matches!(purpose(&data), Purpose::SignIn { user, .. } if user == "ro[31mot"));
}

#[test]
fn the_destination_is_the_last_checked_binding() {
    let bind = |id: &[u8], host: &[u8], forwarding| Bind { host_key: host.to_vec(), session_id: id.to_vec(), signature: Vec::new(), forwarding };
    let mut binds = Bindings::default();
    let sign_in = purpose(&sign_in_data(b"s1", "root", b"k"));
    assert_eq!(binds.destination(&sign_in), Destination::Unknown);
    assert!(binds.push(bind(b"s1", b"hostA", false)));
    assert_eq!(binds.destination(&sign_in), Destination::Host { host_key: b"hostA".to_vec(), user: "root".into(), forwarded: false });
    // a sign-in for a session that is not the last bound one is not trusted
    let other = purpose(&sign_in_data(b"s0", "root", b"k"));
    assert_eq!(binds.destination(&other), Destination::Unknown);
    // a forwarded hop marks the destination
    let mut hops = Bindings::default();
    assert!(hops.push(bind(b"s1", b"hostA", true)));
    assert!(hops.push(bind(b"s2", b"hostB", false)));
    let next = purpose(&sign_in_data(b"s2", "deploy", b"k"));
    assert_eq!(hops.destination(&next), Destination::Host { host_key: b"hostB".to_vec(), user: "deploy".into(), forwarded: true });
    // the cap
    let mut many = Bindings::default();
    for i in 0..MAX_BINDS {
        assert!(many.push(bind(&[u8::try_from(i).unwrap()], b"h", false)));
    }
    assert!(!many.push(bind(b"x", b"h", false)));
    assert_eq!(many.len(), MAX_BINDS);
}

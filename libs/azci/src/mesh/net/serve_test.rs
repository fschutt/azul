use super::*;
use crate::scratch::Held;
use crate::mesh::net::{
    keys::{self, DOMAIN_JOIN},
    pair::{About, Transcript},
    scratch,
};

struct NoJobs;

impl Executor for NoJobs {
    fn start(&self, _: &Spec, _: &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<Box<dyn crate::mesh::net::exec::Running>, String> {
        Err("no jobs in this test".to_string())
    }

    fn open(&self, _: &str) -> Option<Box<dyn crate::mesh::net::exec::Running>> {
        None
    }
}

fn config(home: Home, owner: Option<Owner>, lifetime: Duration) -> Config {
    let identity = keys::load_or_create(&home).unwrap();
    Config { home, identity, owner, name: "box".to_string(), exec: Arc::new(NoJobs), store: None, limit_bytes: 1 << 30, request_lifetime: lifetime, quiet: true }
}

fn founder_server(name: &str, lifetime: Duration) -> Held<Arc<Server>> {
    let keep1 = scratch(name);
    let home = Home::at(keep1.to_path_buf());
    let identity = keys::load_or_create(&home).unwrap();
    let owner = keys::create_owner(&home).unwrap();
    devices::found(&home, &owner, &identity, "box").unwrap();
    Held::new(Server::new(config(home, Some(owner), lifetime)).unwrap(), keep1)
}

/// A request to this server from a new machine called `name`.
fn asking(server: &Server, name: &str) -> Asking {
    let joiner = keys::Identity::generate().unwrap();
    let (nonce_j, nonce_m) = (pair::nonce().unwrap(), pair::nonce().unwrap());
    let transcript = Transcript { joiner_id: *joiner.id().as_bytes(), member_id: *server.identity.id().as_bytes(), joiner_keys: joiner.verify.to_bytes(), nonce_j, nonce_m };
    Asking {
        about: About::this_machine(name),
        suite: joiner.verify.suite.0,
        keys: joiner.verify.to_bytes(),
        joiner_id: transcript.joiner_id,
        member_id: transcript.member_id,
        nonce_j,
        nonce_m,
        sig: keys::sign(&joiner, DOMAIN_JOIN, &transcript.bytes()).unwrap(),
    }
}

#[test]
fn requests_to_join_are_rate_limited_per_address_and_in_all() {
    let server = founder_server("serve-rate", Duration::from_secs(60));
    for _ in 0..JOIN_PER_ADDRESS {
        server.allow_join("10.0.0.1").unwrap();
    }
    assert!(server.allow_join("10.0.0.1").unwrap_err().contains("one address"));
    for number in 0..JOIN_PER_MINUTE - JOIN_PER_ADDRESS {
        server.allow_join(&format!("10.0.1.{number}")).unwrap();
    }
    assert!(server.allow_join("10.0.2.1").unwrap_err().contains("last minute"));
}

#[test]
fn open_requests_are_capped_one_per_machine_and_mirrored_into_files() {
    let server = founder_server("serve-requests", Duration::from_secs(60));
    let first = asking(&server, "m0");
    let handle = server.add_request(first.clone(), None, None, None).unwrap();
    assert_eq!(handle, "m0");
    assert!(server.home.requests_dir().join("m0.json").is_file());
    assert!(server.add_request(first, None, None, None).unwrap_err().contains("open already"), "one request for one machine");
    for number in 1..MAX_REQUESTS {
        server.add_request(asking(&server, &format!("m{number}")), None, None, None).unwrap();
    }
    assert!(server.add_request(asking(&server, "one-too-many"), None, None, None).unwrap_err().contains("the most"));
    assert_eq!(server.waiting().len(), MAX_REQUESTS);
    // a second machine with an open name is refused, the first request stays
    let again = server.take("m3").unwrap();
    assert!(!server.home.requests_dir().join("m3.json").exists());
    let taken = server.add_request(asking(&server, "m4"), None, None, None).unwrap_err();
    assert!(taken.contains("\"m4\" is open"), "{taken}");
    assert_eq!(server.waiting().iter().filter(|r| r.1 == "m4").count(), 1);
    assert_eq!(again.asking.about.name, "m3");
    server.shutdown();
    assert!(server.waiting().is_empty());
    assert!(!server.home.requests_dir().join("m0.json").exists(), "a serving machine that stops takes its requests with it");
}

#[test]
fn a_request_that_ran_out_of_time_is_ended_and_its_machine_told() {
    let server = founder_server("serve-expire", Duration::ZERO);
    let (reply, mut answer) = oneshot::channel();
    server.add_request(asking(&server, "late"), None, None, Some(reply)).unwrap();
    server.expire();
    assert!(server.waiting().is_empty());
    assert!(answer.try_recv().unwrap().unwrap_err().contains("in time"));
    assert!(server.said().iter().any(|line| line.contains("expired")));
}

#[tokio::test]
async fn the_founder_accepts_or_refuses_and_a_member_that_is_not_the_founder_cannot_accept() {
    let server = founder_server("serve-decide", Duration::from_secs(60));
    let (reply, mut refused) = oneshot::channel();
    server.add_request(asking(&server, "no"), None, None, Some(reply)).unwrap();
    assert!(server.decide("no", "refuse").await.unwrap().contains("refused"));
    assert!(refused.try_recv().unwrap().unwrap_err().contains("refused"));
    assert!(server.decide("no", "refuse").await.unwrap_err().contains("no request"), "a request is decided once");
    assert!(server.decide("no", "dance").await.is_err());

    let joiner = asking(&server, "yes");
    let joiner_id = joiner.joiner_hex();
    let (reply, mut accepted) = oneshot::channel();
    server.add_request(joiner, None, None, Some(reply)).unwrap();
    assert!(server.decide("yes", "accept").await.unwrap().contains("epoch 2"));
    let envelope = accepted.try_recv().unwrap().unwrap();
    let list = devices::List::open(&envelope, None).unwrap();
    assert!(list.find(&joiner_id).is_some() && list.epoch == 2);
    assert_eq!(server.list().unwrap().list, list);
    assert!(server.decide("yes", "ask").await.is_err(), "the founder has nobody to ask");

    // a member that is not the founder: same list, no owner key
    let keep2 = scratch("serve-decide-member");
    let home = Home::at(keep2.to_path_buf());
    let identity = keys::load_or_create(&home).unwrap();
    let mut grown = server.list().unwrap().list;
    grown.add(devices::Device::of(&identity, "member", devices::ROLE_MEMBER)).unwrap();
    let owner = keys::load_owner(&server.home).unwrap().unwrap();
    let signed = devices::commit(&server.home, &owner, &grown).unwrap();
    devices::accept(&home, &signed.envelope).unwrap();
    let member = Server::new(config(home, None, Duration::from_secs(60))).unwrap();
    assert!(!member.is_founder());
    member.add_request(asking(&member, "someone"), None, None, None).unwrap();
    let error = member.decide("someone", "accept").await.unwrap_err();
    assert!(error.contains("holds the owner key"), "{error}");
    assert_eq!(member.waiting().len(), 1, "the request is still open");
    assert!(member.edit_list(|_| Ok(())).is_err(), "only the founder changes the list");
}

#[test]
fn a_server_needs_a_list_with_its_machine_in_it() {
    let keep3 = scratch("serve-nolist");
    let home = Home::at(keep3.to_path_buf());
    let error = Server::new(config(home, None, Duration::from_secs(1))).err().unwrap();
    assert!(error.contains("in no network"), "{error}");
    let (owner, other) = (keys::Owner::generate().unwrap(), keys::Identity::generate().unwrap());
    let keep4 = scratch("serve-notinlist");
    let home = Home::at(keep4.to_path_buf());
    devices::found(&home, &owner, &other, "elsewhere").unwrap();
    let error = Server::new(config(home, None, Duration::from_secs(1))).err().unwrap();
    assert!(error.contains("not in the list"), "{error}");
}

#[test]
fn accept_and_ask_take_the_code_of_the_joiner_and_refuse_decides_by_name() {
    let server = founder_server("serve-code", Duration::from_secs(60));
    server.add_request(asking(&server, "laptop"), None, None, None).unwrap();
    let code = server.waiting()[0].2.clone();
    let digits = digits_of(&code);
    assert_eq!(digits.len(), 6, "{code}");
    assert_eq!(server.check_code("laptop", "accept", &code), Ok(()));
    assert_eq!(server.check_code("laptop", "accept", &digits), Ok(()));
    assert_eq!(server.check_code("laptop", "ask", &digits), Ok(()));
    let wrong = if digits.starts_with('0') { "111111" } else { "000000" };
    for given in [wrong, "", "abc"] {
        let why = server.check_code("laptop", "accept", given).unwrap_err();
        assert!(why.contains("differs") && why.contains("stays open"), "{why}");
    }
    assert_eq!(server.check_code("laptop", "refuse", ""), Ok(()));
    assert!(server.check_code("nobody", "accept", &digits).unwrap_err().contains("no request"));
    assert_eq!(server.waiting().len(), 1, "a wrong code leaves the request open");
}

#[test]
fn a_decision_file_carries_who_wrote_it_and_the_digits_of_the_code() {
    let server = founder_server("serve-file", Duration::from_secs(60));
    write_decision(&server.home, "laptop", "accept", "cli", "123 456").unwrap();
    let text = std::fs::read_to_string(server.home.requests_dir().join("laptop.accept")).unwrap();
    assert_eq!(text, "cli\n123456");
    assert!(write_decision(&server.home, "laptop", "dance", "cli", "1").is_err());
}

use super::*;
use crate::{file_worker::Worker, scratch::Held};
use crate::mesh::net::{
    keys::{self, DOMAIN_JOIN},
    members::Role,
    pair::About,
    scratch,
};

struct NoJobs;

impl Executor for NoJobs {
    fn worker(&self) -> Result<Worker, String> {
        Ok(Worker::locked())
    }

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
    let _ = members::found(&home, &owner, &identity, "box", "home").unwrap();
    Held::new(Server::new(config(home, Some(owner), lifetime)).unwrap(), keep1)
}

/// A request to this server from a new machine called `name`.
fn asking(server: &Server, name: &str) -> Asking {
    let joiner = keys::Identity::generate().unwrap();
    let mut asking = Asking {
        about: About::this_machine(name),
        keys: joiner.verify.clone(),
        joiner_dial: joiner.dial(),
        member_id: server.identity.id(),
        member_dial: server.identity.dial(),
        bind: [7; 32],
        nonce_j: pair::nonce().unwrap(),
        nonce_m: pair::nonce().unwrap(),
        sig: Vec::new(),
    };
    asking.sig = keys::sign(&joiner, DOMAIN_JOIN, &asking.transcript().bytes()).unwrap();
    asking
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
    let again = server.take("m3", Which::Named).unwrap();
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

/// Two machines can ask under one name, one after the other. The person compared the code of the first; the second is another machine.
#[tokio::test]
async fn a_machine_that_asks_under_the_name_of_another_one_is_not_accepted_with_the_code_of_the_first() {
    let server = founder_server("serve-exchanged", Duration::from_secs(60));
    let first = asking(&server, "laptop");
    let first_id = first.joiner_id();
    let handle = server.add_request(first, None, None, None).unwrap();
    let compared = server.waiting()[0].2.clone();
    server.check_code(&handle, "accept", &compared).unwrap();

    // act: after the look at the code the first machine goes away, and a stranger asks under its name
    let _ = server.take(&handle, Which::Machine(&first_id)).unwrap();
    let stranger = asking(&server, "laptop");
    let stranger_id = stranger.joiner_id();
    assert_eq!(server.add_request(stranger, None, None, None).unwrap(), handle);

    let why = server.decide_on(&handle, "accept", Which::Code(&compared)).await.unwrap_err();
    assert!(why.contains("the code differs"), "{why}");
    assert!(server.list().unwrap().find(&stranger_id).is_none(), "the stranger is no member");
    // what is left of the first machine takes nothing away from the request of the second
    assert!(server.take(&handle, Which::Machine(&first_id)).is_err());
    assert_eq!(server.waiting().len(), 1, "the request of the second stays open");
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
    let joiner_id = joiner.joiner_id();
    let (reply, mut accepted) = oneshot::channel();
    server.add_request(joiner, None, None, Some(reply)).unwrap();
    assert!(server.decide("yes", "accept").await.unwrap().contains("epoch 2"));
    let text = accepted.try_recv().unwrap().unwrap();
    let owner = keys::load_owner(&server.home).unwrap().unwrap();
    let list = members::read_first("home", &owner.verify, &text).unwrap();
    assert!(list.find(&joiner_id).is_some() && list.serial == 2);
    assert_eq!(server.list().unwrap().members, list.members);
    assert!(server.decide("yes", "ask").await.is_err(), "the founder has nobody to ask");

    // a member that is not the founder: same list, no owner key
    let keep2 = scratch("serve-decide-member");
    let home = Home::at(keep2.to_path_buf());
    let identity = keys::load_or_create(&home).unwrap();
    let added = members::Member::of(&identity, "member", Role::Member);
    let (_, _, text) = server.edit_list(move |network, owner| network.add(owner, &added).map(|(member, view)| (member, view, network.text().unwrap()))).await.unwrap();
    let _ = members::accept_first(&home, "home", &owner.verify, &text).unwrap();
    let member = Server::new(config(home, None, Duration::from_secs(60))).unwrap();
    assert!(!member.is_founder());
    member.add_request(asking(&member, "someone"), None, None, None).unwrap();
    let error = member.decide("someone", "accept").await.unwrap_err();
    assert!(error.contains("holds the owner key"), "{error}");
    assert_eq!(member.waiting().len(), 1, "the request is still open");
    assert!(member.edit_list(|_, _| Ok(())).await.is_err(), "only the founder changes the list");
}

/// The answer to a machine that was accepted can get lost. It asks once more, a person decides once more, and it is in the list once, with its role.
#[tokio::test]
async fn a_machine_that_never_heard_that_it_was_accepted_asks_again_and_keeps_its_role() {
    let server = founder_server("serve-again", Duration::from_secs(60));
    let joiner = asking(&server, "laptop");
    let id = joiner.joiner_id();
    server.add_request(joiner.clone(), None, None, None).unwrap();
    server.decide("laptop", "accept").await.unwrap();
    let changed = server.edit_list(move |network, owner| network.set_role(owner, "laptop", Role::Agent)).await.unwrap();
    assert_eq!(changed.2, members::RoleChange::Changed);

    server.add_request(joiner, None, None, None).unwrap();
    assert_eq!(server.waiting().len(), 1, "nothing is accepted by itself");
    server.decide("laptop", "accept").await.unwrap();
    let view = server.list().unwrap();
    assert_eq!(view.members.len(), 2);
    assert_eq!(view.find(&id).map(|member| (member.name.as_str(), member.role)), Some(("laptop", Role::Agent)));
}

/// Whoever stole the keys of a machine that was taken out asks with them.
#[tokio::test]
async fn the_keys_of_a_machine_that_was_taken_out_never_get_in_again() {
    let server = founder_server("serve-out", Duration::from_secs(60));
    let joiner = asking(&server, "laptop");
    server.add_request(joiner.clone(), None, None, None).unwrap();
    server.decide("laptop", "accept").await.unwrap();
    let (_, view) = server.edit_list(|network, owner| network.remove(owner, "laptop")).await.unwrap();
    let before = view.serial;

    let (reply, mut answer) = oneshot::channel();
    server.add_request(joiner, None, None, Some(reply)).unwrap();
    let why = server.decide("laptop", "accept").await.unwrap_err();
    assert!(why.contains("was taken out of this network") && why.contains("node.key"), "{why}");
    assert!(answer.try_recv().unwrap().unwrap_err().contains("node.key"), "the machine that asks reads what to do");
    let view = server.list().unwrap();
    assert_eq!((view.serial, view.members.len()), (before, 1), "no new list was signed");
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
    let _ = members::found(&home, &owner, &other, "elsewhere", "home").unwrap();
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

#[test]
fn a_gap_between_two_looks_at_the_clock_is_a_sleep_and_a_clock_that_was_set_back_is_none() {
    let (awake, now) = (Awake::new(), now_ms());
    assert_eq!(awake.look(now + 1_000), 0);
    assert_eq!(awake.look(now + 1_000 + SLEPT_MS), 0, "a machine under load is late, too");
    assert_eq!(awake.look(now + 1_001 + 2 * SLEPT_MS), 1);
    assert_eq!((awake.look(now), awake.look(now + 1_000)), (1, 1));
}

/// A job leaves a link into azci's own folder in the place of a file it wrote, of a folder above one, and of its whole folder.
#[cfg(unix)]
#[test]
fn no_link_brings_a_file_of_the_machine_back_as_an_output() {
    use std::os::unix::fs::symlink;
    let base = crate::scratch::Scratch::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/outputs-{}", std::process::id())));
    let (node, work) = (base.join("node"), base.join("work"));
    std::fs::create_dir_all(&node).unwrap();
    std::fs::create_dir_all(work.join("real")).unwrap();
    std::fs::write(node.join("node.key"), "the key of the machine").unwrap();
    std::fs::write(work.join("real/out"), "made").unwrap();
    let node = node.canonicalize().unwrap();
    symlink(node.join("node.key"), work.join("file")).unwrap();
    symlink(&node, work.join("above")).unwrap();
    symlink(&node, base.join("moved")).unwrap();
    let listed = |work: &std::path::Path, name: &str| {
        list_outputs(Worker::locked(), &Finished { status: JobStatus::Passed, exit: Some(0), outputs: vec![name.to_string()], work: work.to_path_buf(), seconds: 0 }).map(|listed| listed.paths.len())
    };
    assert_eq!(listed(&work, "real/out"), Ok(1));
    for (work, name) in [(&work, "file"), (&work, "above/node.key"), (&base.join("moved"), "node.key")] {
        assert!(listed(work, name).is_err(), "{}/{name} came back", work.display());
    }
    // a file that is larger than all that comes back, and takes no room on this disk
    std::fs::File::create(work.join("huge")).unwrap().set_len(1 << 40).unwrap();
    assert!(listed(&work, "huge").unwrap_err().contains("more than 4.0 GiB"));
}

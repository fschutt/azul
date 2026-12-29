//! Tries to get round the settings that the owner of the network made for a machine: a sender that is not ticked, a secret that is not
//! named, a kind of work that is off, settings that somebody else signed, a job that goes on after its sender went out.

use super::*;
use crate::{
    mesh::net::{keys::Owner, rights, seal},
    refusal::{Brings, Refusal},
    rights::{OfMembers, Rule},
};

/// The machine with the owner key, the machine that runs the jobs, and one that sends them. The last one is an agent.
struct Three {
    owner: Owner,
    pc: Node,
    box_: Node,
    exec: Arc<SecretExecutor>,
    home: Home,
    agent: Identity,
    _keep: (Held<Home>, [crate::scratch::Scratch; 2]),
}

/// `pc` holds the owner key, `box` takes the jobs and `agent` sends them.
async fn three(name: &str) -> Three {
    let kept = founder_home(&format!("{name}-pc"));
    let pc = serve(kept.clone(), "pc", ShellExecutor::new(&format!("{name}-pc-exec")), Duration::from_secs(60)).await;
    let (joined, box_home) = join_serving(&pc, &format!("{name}-box")).await;
    let (home, agent, _, agent_home) = join_and_accept(&pc, &format!("{name}-agent")).await;
    // the same machine again, with a runner that takes secrets
    joined._endpoint.close().await;
    let exec = Arc::new(SecretExecutor { shell: ShellExecutor::new(&format!("{name}-exec")), got: Mutex::new(Vec::new()) });
    let box_ = serve(joined.home.clone(), "box", exec.clone(), Duration::from_secs(60)).await;
    let owner = keys::load_owner(&pc.home).unwrap().unwrap();
    let agent_id = agent.id_text();
    pc.server.edit_list(move |network, owner| network.set_role(owner, &agent_id, Role::Agent)).await.unwrap();
    let list = fs::read_to_string(pc.home.members_file()).unwrap();
    for to in [&box_.home, &home] {
        let _ = members::load(to).unwrap().unwrap().0.offer(&list).unwrap();
    }
    client::remember(&home, &box_.id.to_string(), &[box_.addr]).unwrap();
    Three { owner, pc, box_, exec, home, agent, _keep: (kept, [box_home, agent_home]) }
}

impl Three {
    /// Saves the settings of the box on the machine with the owner key.
    fn save(&self, rule: Rule) -> rights::Signed {
        let id = self.box_.id.to_string();
        rights::commit(&self.pc.home, &self.owner, rights::Part::Machines, |record| {
            record.set(&id, rule);
            Ok(())
        }).unwrap()
    }

    /// .. and hands them to the box as another machine does.
    async fn hand_over(&self) -> String {
        let (caller, link) = dial(&self.pc.home, &self.box_).await;
        let pong = caller.ping(&link).await.unwrap();
        caller.sync(&link, &pong).await.unwrap_or_default()
    }

    /// A job of the agent, sent by a program that asks nobody whether it may.
    async fn send(&self, command: &str, pack: Option<&[u8]>) -> Result<String, String> {
        let caller = caller_of(&self.home).await;
        let link = caller.call(&target_of(&self.box_)).await.map_err(|none| none.to_string())?;
        // the tests run side by side, and the agent of each is another
        let keep = scratch(&format!("rights-tree-{}-{}", &self.agent.id_text()[..12], command.len()));
        let store = BlobStore::open(self.home.blobs_dir()).unwrap();
        let secrets = match pack {
            Some(pack) => {
                let verify = caller.ping(&link).await?.keys;
                Some(client::Secrets { key: seal::ask_key(&link, &self.agent.id_text(), &verify).await?, pack })
            }
            None => None,
        };
        client::start_sealed(&link, &self.agent, &store, tree_with(&keep, &format!("a file of the job {command}\n")), &job(command), now_s(), secrets).await.map_err(|error| error.why)
    }

    fn started(&self) -> u32 {
        self.exec.shell.started()
    }

    /// The files that the box fetched.
    fn fetched(&self) -> Vec<String> {
        let mut names = Vec::new();
        files_below(&self.box_.home.blobs_dir(), &self.box_.home.blobs_dir(), &mut names);
        names
    }
}

fn some(names: &[&str]) -> Option<std::collections::BTreeSet<String>> {
    Some(names.iter().map(|name| name.to_string()).collect())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_go_from_machine_to_machine_and_only_the_newest_of_the_owner_count() {
    let net = three("rights-go").await;
    let first = net.save(Rule { tests: false, ..Rule::default() });
    assert!(net.hand_over().await.contains("version 1"));
    assert!(net.send("cargo test", None).await.unwrap_err().contains("no tests"));
    net.save(Rule { builds: false, ..Rule::default() });
    assert!(net.hand_over().await.contains("version 2"));

    // the older ones, ones of another owner, and the good ones with another word in them, from a member
    let (caller, conn) = dial(&net.home, &net.box_).await;
    let other = founder_home("rights-go-other");
    let foreign = rights::commit(&other, &keys::load_owner(&other).unwrap().unwrap(), rights::Part::Machines, |_| Ok(())).unwrap();
    let mut bent = first.envelope.clone();
    bent["body"] = json!(bent["body"].as_str().unwrap().replacen("66616c7365", "74727565", 1));
    for (what, envelope) in [("older", &first.envelope), ("foreign", &foreign.envelope), ("bent", &bent), ("nothing", &json!(null)), ("no text", &json!({"v": 1, "body": 3, "sig": []}))] {
        let answer = first_said(&conn, &Ask::RightsPush { rights: envelope.clone() }).await;
        assert!(matches!(answer, Said::RightsRefused { .. }), "{what}: {answer:?}");
        assert!(rights::status_lines(&net.box_.home).join("\n").contains("refused"), "{what}");
        let id = net.box_.id.to_string();
        assert_eq!(rights::applied(&net.box_.home, &id).unwrap().unwrap().version, 2, "{what}");
        assert!(net.send("cargo build", None).await.unwrap_err().contains("no builds"), "{what}");
    }
    assert_eq!(net.started(), 0);

    // the agent brings the machine nothing, and takes the newest from it
    let pong = caller.ping(&conn).await.unwrap();
    assert_eq!((pong.about["rights"]["epoch"].as_u64(), pong.about["rights"]["builds"].as_bool()), (Some(2), Some(false)));
    caller.sync(&conn, &pong).await.unwrap();
    assert_eq!(rights::load(&net.home).unwrap().unwrap().record.epoch, 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sender_that_is_not_ticked_is_refused_before_anything_is_fetched() {
    let net = three("rights-from").await;
    // a member that is an agent may send while nobody decided
    assert!(net.send("echo one", None).await.is_ok());
    let (fetched, pc) = (net.fetched(), keys::load_or_create(&net.pc.home).unwrap().id_text());
    net.save(Rule { senders: some(&[&pc]), ..Rule::default() });
    net.hand_over().await;
    let why = net.send("echo another one", None).await.unwrap_err();
    assert!(why.contains("do not let this sender"), "{why}");
    let why = net.send("echo secret", Some(PACK)).await.unwrap_err();
    assert!(why.contains("do not let this sender"), "no key for its secrets either: {why}");
    // the name of a ticked machine helps nothing: the key counts
    let id = net.box_.id.to_string();
    net.save(Rule { senders: some(&[&id]), ..Rule::default() });
    net.hand_over().await;
    assert!(net.send("echo third", None).await.is_err());
    assert_eq!((net.started(), net.fetched()), (1, fetched), "nothing of a refused job came here");
    // the machine says so to whoever asks, and only about the one that asks
    let (caller, conn) = dial(&net.home, &net.box_).await;
    assert!(caller.ping(&conn).await.unwrap().about["rights"]["refuses"]["no"] == "sender");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_that_is_not_named_neither_leaves_nor_starts_a_job() {
    let net = three("rights-secret").await;
    net.save(Rule { secrets: some(&["token", "TOKEN2"]), ..Rule::default() });
    net.hand_over().await;
    // a sender that asks nobody
    let why = net.send("echo x", Some(PACK)).await.unwrap_err();
    assert!(why.contains("TOKEN") && !why.contains("hush-hush"), "{why}");
    assert!(net.send("echo x", Some(b"TOKEN2\0two\0TOKEN\0hush-hush\0")).await.is_err(), "beside one that is allowed");
    assert_eq!(net.started(), 0);
    let refusals = || net.box_.server.said().iter().filter(|line| line.contains("refused a job from")).count();
    let told = refusals();
    assert_eq!(told, 2);
    // azci as a sender: its settings are old, the ones of the box are asked before a value goes out
    assert!(rights::load(&net.home).unwrap().is_none());
    let (store, job, _kept) = local_job("rights-secret-job", &name_of(&net.box_), "cat input.txt", "x");
    let agent = keys::load_or_create(&net.home).unwrap();
    let setup = Setup { secrets: azlin_secrets::Zeroizing::new(PACK.to_vec()), ..setup_of(net.home.clone(), agent, Duration::from_secs(60)) };
    follow_in(&setup, &store, &job).await.unwrap();
    assert_eq!(job.state().status, Status::Failed);
    assert!(job.log_tail(9).contains("the secret TOKEN is not one"), "{}", job.log_tail(9));
    assert_eq!(refusals(), told, "the box had nothing to refuse: the job was not sent");
    // named, it goes
    net.save(Rule { secrets: some(&["TOKEN"]), ..Rule::default() });
    net.hand_over().await;
    net.send("echo x", Some(PACK)).await.unwrap();
    assert_eq!((net.started(), net.exec.got.lock().unwrap().as_slice()), (1, PACK));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_jobs_of_a_sender_that_went_out_end() {
    let net = three("rights-out").await;
    let pc = keys::load_or_create(&net.pc.home).unwrap().id_text();
    let ended = |code: String| {
        let exec = net.exec.clone();
        async move { until("the job to end", || exec.shell.open(&code)?.finished()).await.status }
    };
    // the tick is taken away while its job runs
    let code = net.send("sleep 300", None).await.unwrap();
    net.save(Rule { senders: some(&[&pc]), ..Rule::default() });
    net.hand_over().await;
    assert_eq!(ended(code).await, JobStatus::Cancelled);
    // the agent is taken out of the network
    net.save(Rule::default());
    net.hand_over().await;
    let code = net.send("sleep 301", None).await.unwrap();
    let gone = net.agent.id_text();
    net.pc.server.edit_list(move |network, owner| network.remove(owner, &gone)).await.unwrap();
    net.hand_over().await;
    assert_eq!(ended(code).await, JobStatus::Cancelled);
    assert!(net.send("echo again", None).await.is_err());
    assert_eq!(net.started(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_that_are_half_written_or_gone_stop_every_job_until_good_ones_come() {
    let net = three("rights-half").await;
    net.save(Rule { tests: false, ..Rule::default() });
    net.hand_over().await;
    let file = net.box_.home.rights_file();
    let whole = fs::read(&file).unwrap();
    for left in [Some(whole.len() / 2), Some(0), None] {
        match left {
            Some(bytes) => fs::write(&file, &whole[..bytes]).unwrap(),
            None => fs::remove_file(&file).unwrap(),
        }
        let why = net.send("echo x", None).await.unwrap_err();
        assert!(why.contains("takes no job"), "{left:?}: {why}");
        // the others see it, and the next talk brings them back
        assert!(net.hand_over().await.contains("version 1"), "{left:?}");
        assert!(net.send("cargo test", None).await.unwrap_err().contains("no tests"), "{left:?}");
    }
    assert_eq!(net.started(), 0);
    assert!(net.send("echo x", None).await.is_ok());
}

/// The question of a native job, as a member sends it. Whatever it claims, the machine that is asked looks itself.
fn native_question(change: impl FnOnce(&mut crate::native_sent::Ask)) -> String {
    use crate::{approval::HasFile, azci_approve::Sent, azci_json::Ask as Line, own_limits::Limits};
    let asks = std::collections::BTreeSet::from([Line::Native(Limits::small())]);
    let sent = Sent { repository: "github.com/acme/app".to_string(), commit: String::new(), file: None, known: HasFile::No, asks, by_person: std::collections::BTreeSet::new() };
    let mut ask = crate::native_sent::Ask { arch: crate::plan::this_arch(), below: String::new(), command: "make".to_string(), sent };
    change(&mut ask);
    ask.to_command()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_native_job_of_another_machine_needs_the_switch_and_the_approval_and_no_secret() {
    use crate::{azci_json::Ask as Line, own_limits::Limits, workflow::Arch};
    let net = three("rights-native").await;
    let id = net.box_.id.to_string();
    let question = native_question(|_| ());
    let switch = |on: bool| rights::commit(&net.pc.home, &net.owner, rights::Part::Machines, |record| { record.set_native(&id, on); Ok(()) }).unwrap();
    let approve = |asks| rights::commit(&net.pc.home, &net.owner, rights::Part::Repositories, |record| {
        record.repositories = vec![crate::approval::Approval { repository: "github.com/acme/app".to_string(), main: "main".to_string(), commit: "a".repeat(40), at: 1, file: None, asks, once: Default::default() }];
        Ok(())
    }).unwrap();
    let says = |settings: u64| Refusal::NativeOff { settings }.to_string();
    // nobody decided: off
    assert!(net.send(&question, None).await.unwrap_err().contains(&says(0)));
    // approved, and still off
    approve(std::collections::BTreeSet::from([Line::Native(Limits::small())]));
    net.hand_over().await;
    let version = || rights::load(&net.box_.home).unwrap().map_or(0, |signed| signed.record.epoch);
    assert!(net.send(&question, None).await.unwrap_err().contains(&says(version())));
    // a yes that the sender writes down on its own machine is none on this one
    rights::set_native_of_members(&net.home, OfMembers::Taken).unwrap();
    assert!(net.send(&question, None).await.unwrap_err().contains(&says(version())));
    // on in the network, and the person at the machine has the last word
    switch(true);
    net.hand_over().await;
    assert!(net.send(&question, None).await.unwrap_err().contains(&Refusal::NativeNotHere.to_string()));
    rights::set_native_of_members(&net.box_.home, OfMembers::Taken).unwrap();
    // on, but the approval has no such line
    approve(std::collections::BTreeSet::new());
    net.hand_over().await;
    let why = net.send(&question, None).await.unwrap_err();
    assert!(why.contains("acme/app"), "{why}");
    approve(std::collections::BTreeSet::from([Line::Native(Limits::small())]));
    net.hand_over().await;
    // all is well but for what it brings, its processor, its repository
    let why = net.send(&question, Some(PACK)).await.unwrap_err();
    assert!(why.contains(&Refusal::NativeBrings { what: Brings::Secrets }.to_string()), "{why}");
    let other = if crate::plan::this_arch() == Arch::X64 { Arch::Arm64 } else { Arch::X64 };
    let why = net.send(&native_question(|ask| ask.arch = other), None).await.unwrap_err();
    assert!(why.contains(&Refusal::Processor { wanted: other, here: crate::plan::this_arch() }.to_string()), "{why}");
    let why = net.send(&native_question(|ask| ask.sent.repository = "github.com/acme/else".to_string()), None).await.unwrap_err();
    assert!(why.contains("acme/else"), "{why}");
    assert_eq!((net.started(), net.fetched()), (0, Vec::<String>::new()), "nothing of a refused job came here");
    // and then it is taken: the runner of this test only shows that the job reached it
    let code = net.send(&native_question(|ask| ask.command = "sleep 300".to_string()), None).await.unwrap();
    assert_eq!(net.started(), 1);
    // one place stays for the other jobs
    assert!(net.send(&question, None).await.unwrap_err().contains("1 native jobs of other machines already"));
    assert!(net.send("echo plain", None).await.is_ok());
    let _ = net.exec.shell.open(&code).unwrap().cancel();
    until("the place to be free", || net.exec.shell.open(&code)?.finished()).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    // saved again in the window without the switch, it stays; switched off, it is off
    net.save(Rule { heavy: Some(true), ..Rule::default() });
    net.hand_over().await;
    assert!(net.send(&native_question(|ask| ask.command = "make again".to_string()), None).await.is_ok());
    switch(false);
    net.hand_over().await;
    assert!(net.send(&native_question(|ask| ask.command = "make it".to_string()), None).await.unwrap_err().contains(&says(version())));
    // and the person can take the yes back at any time
    switch(true);
    net.hand_over().await;
    rights::set_native_of_members(&net.box_.home, OfMembers::NotTaken).unwrap();
    assert!(net.send(&native_question(|ask| ask.command = "make this".to_string()), None).await.unwrap_err().contains(&Refusal::NativeNotHere.to_string()));
}

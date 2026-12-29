use super::*;
use crate::mesh::net::{
    keys::Identity,
    members::{self, Member, Network, Role, RoleChange},
    network,
    scratch,
};

/// The machine with the owner key and a member of its network, each with a folder of its own.
struct Net {
    owner: Owner,
    /// As the machine with the owner key has it.
    network: Network,
    pc: Home,
    box_: Home,
    box_id: String,
    _keep: [crate::scratch::Scratch; 2],
}

fn net(name: &str) -> Net {
    let keep = [scratch(&format!("{name}-pc")), scratch(&format!("{name}-box"))];
    let (pc, box_) = (Home::at(keep[0].to_path_buf()), Home::at(keep[1].to_path_buf()));
    let me = keys::load_or_create(&pc).unwrap();
    let owner = keys::create_owner(&pc).unwrap();
    let (network, _) = members::found(&pc, &owner, &me, "pc", "home").unwrap();
    let member = keys::load_or_create(&box_).unwrap();
    let (_, view) = network.add(&owner, &Member::of(&member, "box", Role::Member)).unwrap();
    let _ = members::accept_first(&box_, &view.name, &view.owner, &network.text().unwrap()).unwrap();
    Net { owner, network, pc, box_, box_id: member.id_text(), _keep: keep }
}

fn no_tests() -> Rule {
    Rule { tests: false, ..Rule::default() }
}

impl Net {
    fn save(&self, rule: Rule) -> Signed {
        commit(&self.pc, &self.owner, Part::Machines, |record| {
            record.set(&self.box_id, rule);
            Ok(())
        })
        .unwrap()
    }

    fn rule(&self) -> Applied {
        applied(&self.box_, &self.box_id).unwrap().unwrap()
    }
}

#[test]
fn a_machine_follows_what_the_owner_signed_and_says_since_when() {
    let net = net("rights-follow");
    assert_eq!((net.rule().rule, net.rule().version), (Rule::default(), 0), "without settings the defaults hold");
    let signed = net.save(no_tests());
    assert_eq!(offer(&net.box_, &signed.envelope, "pc"), Ok(Offered::Taken(1)));
    assert_eq!((net.rule().rule, net.rule().version), (no_tests(), 1));
    assert_eq!(offer(&net.box_, &signed.envelope, "pc"), Ok(Offered::Held(1)), "the same ones again change nothing");
    let state = State::load(&net.box_).unwrap();
    assert_eq!((state.epoch, state.from.as_str(), state.refused), (1, "pc", None));
    assert!(status_lines(&net.box_)[0].contains("version 1 since"));
    assert_eq!(pong_part(&net.box_, &net.box_id)["tests"], json!(false));
}

#[test]
fn older_foreign_and_altered_settings_change_nothing_and_are_told() {
    let net = net("rights-refuse");
    let first = net.save(Rule::default());
    let second = net.save(no_tests());
    assert_eq!(offer(&net.box_, &second.envelope, "pc"), Ok(Offered::Taken(2)));
    let still = |offered: Result<Offered, Fault>, wanted: &dyn Fn(&Fault) -> bool| {
        let why = offered.unwrap_err();
        assert!(wanted(&why), "{why:?}");
        assert_eq!((net.rule().rule, net.rule().version), (no_tests(), 2));
        let told = status_lines(&net.box_).join("\n");
        assert!(told.contains("refused settings from mallory") && told.contains(&why.to_string()), "{told}");
    };
    let unsigned = |why: &Fault| matches!(why, Fault::Signature(_));
    still(offer(&net.box_, &first.envelope, "mallory"), &|why| *why == Fault::Older { version: 1, seen: 2 });

    // the owner of another network, with a record for this one and with one of its own
    let other = super::tests::net("rights-refuse-other");
    let foreign = Record { network: net.network.now().unwrap().id(), epoch: 9, issued: 1, runners: Vec::new(), repositories: Vec::new() };
    assert!(foreign.sign(&other.owner).is_err(), "it does not even sign for a network that is not its own");
    let body = foreign.body().unwrap();
    let forged = json!({"v": 1, "body": hex(&body), "sig": hex(&other.owner.sign(DOMAIN_RIGHTS, &body).unwrap())});
    still(offer(&net.box_, &forged, "mallory"), &unsigned);
    still(offer(&net.box_, &other.save(Rule::default()).envelope, "mallory"), &unsigned);

    // the owner's key, but for another network, another purpose or with other words
    let elsewhere = Record { network: "0".repeat(64), ..foreign.clone() }.body().unwrap();
    let signed = |body: &[u8], domain: &str| json!({"v": 1, "body": hex(body), "sig": hex(&net.owner.sign(domain, body).unwrap())});
    still(offer(&net.box_, &signed(&elsewhere, DOMAIN_RIGHTS), "mallory"), &|why| *why == Fault::OtherNetwork);
    still(offer(&net.box_, &signed(&body, super::super::keys::DOMAIN_RELEASE), "mallory"), &unsigned);
    let mut altered = second.envelope.clone();
    altered["body"] = json!(hex(&Record { epoch: 3, runners: Vec::new(), ..second.record.clone() }.body().unwrap()));
    still(offer(&net.box_, &altered, "mallory"), &unsigned);

    // a member signs with its own key
    let member = keys::load_or_create(&net.box_).unwrap();
    let own = json!({"v": 1, "body": hex(&body), "sig": hex(&keys::sign(&member, DOMAIN_RIGHTS, &body).unwrap())});
    still(offer(&net.box_, &own, "mallory"), &unsigned);

    // the same number with other words, by the owner's own hand
    let twin = signed(&Record { runners: Vec::new(), ..second.record.clone() }.body().unwrap(), DOMAIN_RIGHTS);
    still(offer(&net.box_, &twin, "mallory"), &|why| *why == Fault::Twice { version: 2 });
}

#[test]
fn settings_that_cannot_be_read_any_more_stop_every_job_until_they_come_again() {
    let net = net("rights-damaged");
    let first = net.save(Rule::default());
    let second = net.save(no_tests());
    assert_eq!(offer(&net.box_, &second.envelope, "pc"), Ok(Offered::Taken(2)));
    let whole = std::fs::read(net.box_.rights_file()).unwrap();
    for damage in [Some(&whole[..whole.len() / 2]), Some(&b""[..]), None] {
        match damage {
            Some(bytes) => std::fs::write(net.box_.rights_file(), bytes).unwrap(),
            None => std::fs::remove_file(net.box_.rights_file()).unwrap(),
        }
        assert!(matches!(applied(&net.box_, &net.box_id), Err(Refusal::Unreadable(Fault::Damaged(_) | Fault::Gone { seen: 2 }))));
        assert!(status_lines(&net.box_)[0].contains("no job runs here"));
        assert!(offer(&net.box_, &first.envelope, "pc").is_err(), "an older one does not come in through the gap");
        assert_eq!(offer(&net.box_, &second.envelope, "pc"), Ok(Offered::Taken(2)));
        assert_eq!(net.rule().rule, no_tests());
    }
    // the file of before, put back by hand
    std::fs::write(net.box_.rights_file(), first.envelope.to_string()).unwrap();
    assert_eq!(applied(&net.box_, &net.box_id), Err(Refusal::Unreadable(Fault::Older { version: 1, seen: 2 })));
    assert_eq!(offer(&net.box_, &second.envelope, "pc"), Ok(Offered::Taken(2)));
}

#[test]
fn an_unknown_key_or_a_wrong_form_is_refused() {
    let net = net("rights-form");
    let list = net.network.now().unwrap();
    let good = Runner { id: net.box_id.clone(), rule: no_tests(), native: false }.json();
    let try_one = |change: &dyn Fn(&mut Value)| {
        let mut body = json!({"v": 1, "network": list.id(), "epoch": 1, "issued": 1, "runners": [good.clone()], "repositories": []});
        change(&mut body);
        let bytes = body.to_string().into_bytes();
        let envelope = json!({"v": 1, "body": hex(&bytes), "sig": hex(&net.owner.sign(DOMAIN_RIGHTS, &bytes).unwrap())});
        Record::open(&envelope, &list)
    };
    assert_eq!(try_one(&|_| {}).unwrap().rule_of(&net.box_id), no_tests());
    let bad: [(&str, &dyn Fn(&mut Value)); 9] = [
        ("a limit that this azci does not know", &|body| body["runners"][0]["night_only"] = json!(true)),
        ("a word more at the top", &|body| body["until"] = json!(5)),
        ("a missing switch", &|body| {
            body["runners"][0].as_object_mut().unwrap().remove("tests");
        }),
        ("a switch that is a text", &|body| body["runners"][0]["builds"] = json!("false")),
        ("a name for an id", &|body| body["runners"][0]["senders"] = json!(["box"])),
        ("a secret that is no name", &|body| body["runners"][0]["secrets"] = json!(["A B"])),
        ("secrets that are no list", &|body| body["runners"][0]["secrets"] = json!("KEY")),
        ("one machine twice", &|body| body["runners"] = json!([good.clone(), good.clone()])),
        ("a later version", &|body| body["v"] = json!(2)),
    ];
    for (what, change) in bad {
        assert!(try_one(change).is_err(), "{what}");
    }
}

#[test]
fn a_change_names_only_members_and_raises_the_number() {
    let net = net("rights-commit");
    let agent = Identity::generate().unwrap();
    let _ = net.network.add(&net.owner, &Member::of(&agent, "helper", Role::Member)).unwrap();
    let set = |name: &str, role: Role| net.network.set_role(&net.owner, name, role).map(|(_, _, change)| change);
    assert_eq!(set("helper", Role::Agent), Ok(RoleChange::Changed));
    assert_eq!(set("helper", Role::Agent), Ok(RoleChange::WasSo));
    assert!(set("pc", Role::Agent).is_err(), "the owner stays the owner");
    assert!(set("helper", Role::Founder).is_err());
    assert_eq!(net.network.now().unwrap().find(&agent.id()).unwrap().role, Role::Agent);

    let rule = Rule { senders: Some([agent.id_text(), "f".repeat(96)].into()), ..Rule::default() };
    let signed = net.save(rule);
    assert_eq!(signed.record.rule_of(&net.box_id).senders, Some([agent.id_text()].into()), "an id that is no member goes out");
    let _ = net.network.remove(&net.owner, "helper").unwrap();
    let signed = commit(&net.pc, &net.owner, Part::Machines, |_| Ok(())).unwrap();
    assert_eq!((signed.record.epoch, signed.record.rule_of(&net.box_id).senders), (2, Some(BTreeSet::new())), "nobody is left, and that is not everybody");
    let signed = net.save(Rule::default());
    assert!(signed.record.runners.is_empty() && signed.record.epoch == 3);
    let stranger = Owner::generate().unwrap();
    assert!(commit(&net.pc, &stranger, Part::Machines, |_| Ok(())).is_err());
    assert_eq!(load(&net.pc).unwrap().unwrap().record.epoch, 3);
}

#[test]
fn notes_that_cannot_be_read_stop_every_job_and_open_no_way_for_older_settings() {
    let net = net("rights-notes");
    let first = net.save(Rule::default());
    let second = net.save(no_tests());
    assert_eq!(offer(&net.box_, &second.envelope, "pc"), Ok(Offered::Taken(2)));
    std::fs::write(net.box_.rights_state_file(), "{\"epoch\"").unwrap();
    assert!(matches!(applied(&net.box_, &net.box_id), Err(Refusal::Unreadable(Fault::Damaged(_)))));
    assert!(status_lines(&net.box_)[0].contains("no job runs here"));
    assert_eq!(offer(&net.box_, &first.envelope, "mallory"), Err(Fault::Older { version: 1, seen: 2 }));
    assert!(applied(&net.box_, &net.box_id).is_err());
    assert_eq!(offer(&net.box_, &second.envelope, "pc"), Ok(Offered::Taken(2)), "the ones that it holds mend the notes");
    assert_eq!(net.rule().rule, no_tests());
}

#[test]
fn a_machine_that_joins_has_to_have_the_settings_that_the_list_names() {
    let net = net("rights-joins");
    let first = net.save(Rule::default());
    let second = net.save(no_tests());
    let (_, view) = net.network.add(&net.owner, &Member::of(&Identity::generate().unwrap(), "new", Role::Member)).unwrap();
    assert_eq!(view.settings, 2);
    // the box was never offered settings, or lost all it had of them
    let (box_network, _) = members::load(&net.box_).unwrap().unwrap();
    assert_eq!(box_network.offer(&net.network.text().unwrap()).unwrap().view.settings, 2);
    assert_eq!(applied(&net.box_, &net.box_id), Err(Refusal::Unreadable(Fault::Gone { seen: 2 })), "it does not start on the defaults");
    assert_eq!(offer(&net.box_, &first.envelope, "mallory"), Err(Fault::Older { version: 1, seen: 2 }));
    assert_eq!(offer(&net.box_, &second.envelope, "pc"), Ok(Offered::Taken(2)));
    assert_eq!(net.rule().rule, no_tests());
    // the owner lost both files: they are not taken for none, and the ones that start anew have a higher number all the same
    std::fs::remove_file(net.pc.rights_file()).unwrap();
    std::fs::remove_file(net.pc.rights_state_file()).unwrap();
    assert!(commit(&net.pc, &net.owner, Part::Machines, |_| Ok(())).is_err());
    let (signed, anew) = start_anew(&net.pc, &net.owner).unwrap();
    assert_eq!((signed.record.epoch, anew), (3, Anew::NothingLeft));
}

/// An azci of before wrote an approval whose hosts name no job. The owner has held the box to no secret at all, and that is no part of the approval.
#[test]
fn an_approval_that_cannot_be_read_opens_no_machine_that_the_owner_closed() {
    let net = net("rights-old-approval");
    let closed = Rule { secrets: Some(BTreeSet::new()), senders: Some(BTreeSet::new()), ..no_tests() };
    net.save(closed.clone());
    let mut body: Value = serde_json::from_slice(&net.save(closed.clone()).record.body().unwrap()).unwrap();
    body["repositories"] = json!([{"repository": "github.com/acme/shop", "asks": [{"ask": "allow", "of": {"host": "a.example", "classical": false}}]}]);
    let body = serde_json::to_vec(&body).unwrap();
    let old = json!({"v": 1, "body": hex(&body), "sig": hex(&net.owner.sign(DOMAIN_RIGHTS, &body).unwrap())});
    std::fs::write(net.pc.rights_file(), old.to_string()).unwrap();
    assert!(matches!(load(&net.pc), Err(Fault::Damaged(why)) if why.contains("github.com/acme/shop")));
    let (signed, anew) = start_anew(&net.pc, &net.owner).unwrap();
    assert_eq!((anew, signed.record.epoch, signed.record.repositories.len()), (Anew::MachinesStay, 3, 0));
    assert_eq!((signed.record.rule_of(&net.box_id), load(&net.pc).unwrap().map(|held| held.record.epoch)), (closed, Some(3)));
    // the person asks for the defaults of settings that can be read
    let (signed, anew) = start_anew(&net.pc, &net.owner).unwrap();
    assert_eq!((anew, signed.record.rule_of(&net.box_id)), (Anew::Defaults, Rule::default()));
    // an older record with rules that are wider does not come back this way
    std::fs::write(net.pc.rights_file(), old.to_string()).unwrap();
    assert_eq!(start_anew(&net.pc, &net.owner).unwrap().1, Anew::NothingLeft);
}

#[test]
fn settings_that_were_saved_raise_the_floor_of_the_list() {
    let net = net("rights-floor");
    let first = net.save(Rule::default());
    let second = net.save(no_tests());
    assert_eq!(net.network.now().unwrap().settings, 2);
    let (box_network, _) = members::load(&net.box_).unwrap().unwrap();
    let _ = box_network.offer(&net.network.text().unwrap()).unwrap();
    assert_eq!(offer(&net.box_, &second.envelope, "pc"), Ok(Offered::Taken(2)));
    for gone in [net.box_.rights_file(), net.box_.rights_state_file()] {
        std::fs::remove_file(gone).unwrap();
    }
    assert_eq!(applied(&net.box_, &net.box_id), Err(Refusal::Unreadable(Fault::Gone { seen: 2 })));
    assert_eq!(offer(&net.box_, &first.envelope, "mallory"), Err(Fault::Older { version: 1, seen: 2 }));
    assert_eq!(offer(&net.box_, &second.envelope, "pc"), Ok(Offered::Taken(2)));
}

#[test]
fn a_machine_whose_key_is_not_in_the_list_has_no_defaults() {
    let net = net("rights-key");
    net.save(no_tests());
    let other = Identity::generate().unwrap().id_text();
    assert_eq!(applied(&net.pc, &other), Err(Refusal::Outside));
    assert_eq!(applied(&net.pc, ""), Err(Refusal::Outside));
}

#[test]
fn a_member_that_was_taken_out_is_one_no_more_and_a_strange_id_never_was() {
    let net = net("rights-member");
    assert_eq!(is_member_in(&net.pc, &net.box_id), Ok(()));
    for strange in ["", "box", &"0".repeat(net.box_id.len())] {
        assert_eq!(is_member_in(&net.pc, strange), Err(Refusal::NoMember), "{strange:?}");
    }
    let _ = net.network.remove(&net.owner, "box").unwrap();
    assert_eq!(is_member_in(&net.pc, &net.box_id), Err(Refusal::NoMember));
    std::fs::remove_file(net.pc.network_file()).unwrap();
    assert!(matches!(is_member_in(&net.pc, &net.box_id), Err(Refusal::Unreadable(_))), "a list that is gone says yes to nobody");
}

#[test]
fn a_machine_outside_the_network_gets_no_secret() {
    let net = net("rights-stranger");
    let see = |name: &str| of_named_in(&net.pc, name).unwrap().may_see("TOKEN");
    let stranger = Err(Refusal::Stranger { name: "TOKEN".to_string() });
    assert_eq!((see("box"), see("stranger")), (Ok(()), stranger.clone()), "nobody chose anything");
    net.save(Rule { secrets: Some(["TOKEN".to_string()].into()), ..Rule::default() });
    assert_eq!((see("box"), see("stranger")), (Ok(()), stranger.clone()));
    net.save(Rule::default());
    assert_eq!((see("box"), see("stranger")), (Ok(()), stranger), "back to the defaults opens nothing for it");
}

#[test]
fn a_network_that_lost_its_list_is_not_no_network() {
    let net = net("rights-no-list");
    net.save(no_tests());
    std::fs::remove_file(net.pc.members_file()).unwrap();
    assert!(matches!(of_named_in(&net.pc, "stranger"), Err(Refusal::Unreadable(Fault::System(_)))), "the list is gone");
    std::fs::remove_file(net.pc.network_file()).unwrap();
    assert!(matches!(of_named_in(&net.pc, "stranger"), Err(Refusal::Unreadable(Fault::Damaged(_)))));
    assert!(matches!(applied(&net.pc, &net.box_id), Err(Refusal::Unreadable(Fault::Damaged(_)))));
    std::fs::remove_file(net.pc.rights_file()).unwrap();
    std::fs::remove_file(net.pc.rights_state_file()).unwrap();
    std::fs::write(net.pc.members_file(), "a list").unwrap();
    assert!(applied(&net.pc, &net.box_id).is_err(), "a list is there still");
    // azci leave takes the rest away
    network::forget_rest(&net.pc).unwrap();
    assert_eq!(applied(&net.pc, &net.box_id), Ok(None));
}

#[test]
fn a_machine_that_joins_after_it_lost_its_network_is_not_held_to_the_settings_of_the_old_one() {
    let (old, new) = (net("rights-lost-old"), net("rights-lost-new"));
    old.save(Rule::default());
    let second = old.save(no_tests());
    assert_eq!(offer(&old.box_, &second.envelope, "pc"), Ok(Offered::Taken(2)));
    std::fs::remove_file(old.box_.network_file()).unwrap();
    assert!(applied(&old.box_, &old.box_id).is_err());
    let first = new.save(no_tests());
    let view = new.network.now().unwrap();
    let _ = members::accept_first(&old.box_, &view.name, &view.owner, &new.network.text().unwrap()).unwrap();
    assert_eq!(offer(&old.box_, &first.envelope, "pc"), Ok(Offered::Taken(1)));
}

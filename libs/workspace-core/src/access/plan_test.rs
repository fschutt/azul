use super::*;
use crate::{access::model::Holding, groups::GroupCtx, groups_ops::sample_with_groups, limits::Limits};

const TODAY: u32 = 20_833;

fn id(ws: &Workspace, local: &str) -> String {
    ws.person(&address(ws, local)).map(|p| p.id.clone()).unwrap()
}

fn address(ws: &Workspace, local: &str) -> String {
    format!("{local}@{}", ws.domains[0].name)
}

fn entry(kind: RefKind, id: &str, person: Option<&str>) -> Entry {
    Entry { item: Ref::new(kind, id, id), person: person.map(str::to_string), made_at: None }
}

fn takes(plan: &Plan) -> Vec<(&Place, Vec<&str>)> {
    plan.steps.iter().filter_map(|w| if let Work::Take { place, items, .. } | Work::Look { place, items } = w { Some((place, items.iter().map(|i| i.id.as_str()).collect())) } else { None }).collect()
}

#[test]
fn a_member_leaves_with_what_is_theirs_and_nothing_of_the_others() {
    let mut ws = sample_with_groups();
    let (clara, ben) = (id(&ws, "clara"), id(&ws, "ben"));
    let shell = Place::Shell { server: "s".into() };
    for (person, id) in [(&clara, "SHA256:clara"), (&ben, "SHA256:ben")] {
        ws.access.holdings.push(Holding { person: person.clone(), place: shell.clone(), item: Ref::new(RefKind::SshKey, id, ""), device: String::new() });
    }
    let seen = Seen { entries: ["SHA256:clara", "SHA256:ben", "SHA256:who"].iter().map(|k| entry(RefKind::SshKey, k, None)).collect(), ..Seen::default() };
    let looks: Looks = [(shell.clone(), Ok(seen))].into();
    let plan = plan_removal(&ws, &ws.access, &looks, &[shell.clone()], &clara, &Choice::default(), 0).unwrap();
    assert_eq!(takes(&plan), [(&shell, vec!["SHA256:clara"])]);
    assert!(plan.steps.contains(&Work::Hand(Hand::Unassigned { place: shell, count: 1 })), "the key of nobody is asked about");
    assert!(!plan.steps.iter().any(|w| matches!(w, Work::Hand(Hand::SigningKeys | Hand::Provider { .. }))), "a member never had the keys of an admin");
}

/// A key that gives orders to a server opens it as an SSH key does: an order can put an SSH key there.
#[test]
fn a_key_for_orders_leaves_with_the_person_and_one_of_nobody_is_asked_about() {
    let mut ws = sample_with_groups();
    let clara = id(&ws, "clara");
    let shell = Place::Shell { server: "s".into() };
    ws.access.hold(&shell, Ref::new(RefKind::OrderKey, "c1", "Clara, laptop"), &clara);
    let seen = Seen { entries: ["c1", "d0"].iter().map(|key| entry(RefKind::OrderKey, key, None)).collect(), ..Seen::default() };
    let looks: Looks = [(shell.clone(), Ok(seen))].into();
    let plan = plan_removal(&ws, &ws.access, &looks, &[shell.clone()], &clara, &Choice::default(), 0).unwrap();
    assert_eq!(takes(&plan), [(&shell, vec!["c1"])]);
    assert!(plan.steps.contains(&Work::Hand(Hand::Unassigned { place: shell, count: 1 })), "{:?}", plan.steps);
}

#[test]
fn a_place_that_did_not_answer_is_in_the_plan() {
    let ws = sample_with_groups();
    let clara = id(&ws, "clara");
    let shell = Place::Shell { server: "s".into() };
    let off = Off::unreachable(Words::new("azworkspace-ssh-unreachable").arg("host", "x"));
    let looks: Looks = [(shell.clone(), Err(off.clone()))].into();
    let plan = plan_removal(&ws, &ws.access, &looks, &[shell.clone()], &clara, &Choice::default(), 0).unwrap();
    assert_eq!(plan.off, [(shell.clone(), off.why)]);
    assert!(plan.steps.contains(&Work::Look { place: shell, items: vec![] }), "asked first: an empty list proves nothing");
}

#[test]
fn an_admin_who_leaves_takes_keys_on_other_mailboxes_along_unless_they_are_spared() {
    let mut ws = sample_with_groups();
    let (ben, bens, claras) = (id(&ws, "ben"), address(&ws, "ben"), address(&ws, "clara"));
    let mail = Place::Mail { server: "s".into() };
    let seen = Seen {
        entries: vec![entry(RefKind::Mailbox, &bens, Some(&bens)), entry(RefKind::Mailbox, &claras, Some(&claras)), entry(RefKind::AppPassword, "c/1", Some(&claras)), entry(RefKind::MailApp, "app", None)],
        ..Seen::default()
    };
    let looks: Looks = [(mail.clone(), Ok(seen))].into();
    let plan_of = |ws: &Workspace, choice: &Choice| plan_removal(ws, &ws.access, &looks, &[mail.clone()], &ben, choice, 0).unwrap();
    ws.set_role(&ben, Role::Member).unwrap();
    assert_eq!(takes(&plan_of(&ws, &Choice::default())), [(&mail, vec![bens.as_str()])]);
    ws.set_role(&ben, Role::Admin).unwrap();
    let plan = plan_of(&ws, &Choice::default());
    assert_eq!(plan.foreign.len(), 2);
    assert_eq!(takes(&plan), [(&mail, vec![bens.as_str(), "c/1", "app"])]);
    let spare = Choice { spare: vec![Ref::new(RefKind::AppPassword, "c/1", "")], ..Choice::default() };
    assert_eq!(takes(&plan_of(&ws, &spare)), [(&mail, vec![bens.as_str(), "app"])]);
}

#[test]
fn leaving_a_group_takes_only_the_places_of_that_group() {
    let limits = Limits::default();
    let mut before = sample_with_groups();
    let (anna, clara) = (id(&before, "anna"), id(&before, "clara"));
    let docs = before.groups.groups.iter().find(|g| g.name == "Docs team").unwrap().id.clone();
    let release = before.groups.groups.iter().find(|g| g.name == "Release 2.0").unwrap().id.clone();
    let site = |host: &str| Place::Site { host: host.into(), network: "n".into() };
    before.access.bindings.push(crate::access::model::Binding { place: site("docs.example"), group: docs.clone() });
    // the site knows her by the address, in its own spelling
    let claras = address(&before, "Clara");
    let member = |place: &Place| (place.clone(), Ok(Seen { entries: vec![entry(RefKind::SiteMember, &claras, Some(&claras))], ..Seen::default() }));
    let places = [site("docs.example"), site("all.example")];
    let looks: Looks = places.iter().map(member).collect();
    let c = GroupCtx { actor: &anna, today: TODAY, limits: &limits };
    let mut after = before.clone();
    after.remove_member(&c, &docs, &clara).unwrap();
    assert!(plan_change((&before, TODAY), (&after, TODAY), &looks, &places).is_empty(), "still in through the project below");
    after.remove_member(&c, &release, &clara).unwrap();
    let plans = plan_change((&before, TODAY), (&after, TODAY), &looks, &places);
    assert_eq!(plans.len(), 1);
    assert_eq!((plans[0].0.as_str(), takes(&plans[0].1)), (clara.as_str(), vec![(&places[0], vec![claras.as_str()])]));
    assert!(plan_change((&after, TODAY), (&before, TODAY), &looks, &places).is_empty(), "coming in takes nothing away");
}

#[test]
fn a_membership_that_ended_on_a_day_counts_as_a_change() {
    let mut ws = sample_with_groups();
    let emil = id(&ws, "emil");
    let release = ws.groups.groups.iter().find(|g| g.name == "Release 2.0").unwrap().id.clone();
    let site = Place::Site { host: "r.example".into(), network: "n".into() };
    ws.access.bindings.push(crate::access::model::Binding { place: site.clone(), group: release.clone() });
    let end = ws.groups.membership(&release, &emil).unwrap().expires_on.unwrap();
    assert!(wanted(&ws, &ws.access, &emil, &site, end - 1));
    assert!(!wanted(&ws, &ws.access, &emil, &site, end));
    let seen = Seen { entries: vec![entry(RefKind::SiteMember, &emil, Some(&emil))], ..Seen::default() };
    let looks: Looks = [(site.clone(), Ok(seen))].into();
    assert_eq!(plan_change((&ws, end - 1), (&ws, end), &looks, &[site.clone()])[0].0, emil);
    assert!(plan_change((&ws, end), (&ws, end + 1), &looks, &[site]).is_empty(), "once");
}

#[test]
fn an_admin_who_becomes_a_member_loses_the_servers() {
    let mut before = sample_with_groups();
    let ben = id(&before, "ben");
    before.set_role(&ben, Role::Admin).unwrap();
    let shell = Place::Shell { server: "s".into() };
    before.access.holdings.push(Holding { person: ben.clone(), place: shell.clone(), item: Ref::new(RefKind::SshKey, "SHA256:ben", ""), device: String::new() });
    let mut after = before.clone();
    after.set_role(&ben, Role::Member).unwrap();
    let plans = plan_change((&before, TODAY), (&after, TODAY), &Looks::new(), &[shell.clone()]);
    assert_eq!(takes(&plans[0].1), [(&shell, vec!["SHA256:ben"])]);
}

#[test]
fn a_lost_device_takes_only_what_is_on_it() {
    let mut ws = Workspace::default();
    let shell = Place::Shell { server: "s".into() };
    for (id, device) in [("SHA256:laptop", "Laptop"), ("SHA256:desk", "Desktop")] {
        ws.access.holdings.push(Holding { person: "a@b.example".into(), place: shell.clone(), item: Ref::new(RefKind::SshKey, id, ""), device: device.into() });
    }
    let plan = plan_device(&ws, "a@b.example", "laptop");
    assert_eq!(plan.steps, [Work::Take { place: shell, items: vec![Ref::new(RefKind::SshKey, "SHA256:laptop", "")], whole: false }]);
}

#[test]
fn a_stricter_sign_in_rule_shortens_the_sign_in_of_the_site() {
    let limits = Limits::default();
    let mut ws = sample_with_groups();
    let (anna, clara) = (id(&ws, "anna"), id(&ws, "clara"));
    let site = Place::Site { host: "a.example".into(), network: "n".into() };
    let seen = Seen { entries: vec![entry(RefKind::SiteMember, &clara, Some(&clara))], hours: Some(12), ..Seen::default() };
    let looks: Looks = [(site.clone(), Ok(seen))].into();
    assert!(plan_hours(&ws, &ws.access, &looks, TODAY).is_empty(), "12 hours are allowed");
    let docs = ws.groups.groups.iter().find(|g| g.name == "Docs team").unwrap().id.clone();
    let c = GroupCtx { actor: &anna, today: TODAY, limits: &limits };
    ws.set_group_policy(&c, &docs, crate::group_policy::PolicyPatch { credential_hours: Some(4), ..Default::default() }).unwrap();
    assert_eq!(plan_hours(&ws, &ws.access, &looks, TODAY), [(site, 4)]);
}

#[test]
fn stricter_rules_ask_the_people_they_newly_hold_for() {
    let limits = Limits::default();
    let mut before = sample_with_groups();
    let (anna, clara, dora) = (id(&before, "anna"), id(&before, "clara"), id(&before, "dora"));
    for (person, device) in [(&clara, "Laptop"), (&clara, "Phone"), (&clara, "Tablet"), (&dora, "Laptop")] {
        before.access.holdings.push(Holding { person: person.clone(), place: Place::Mesh, item: Ref::new(RefKind::Machine, format!("{person}-{device}"), ""), device: device.into() });
    }
    let docs = before.groups.groups.iter().find(|g| g.name == "Docs team").unwrap().id.clone();
    let c = GroupCtx { actor: &anna, today: TODAY, limits: &limits };
    let mut after = before.clone();
    after.set_group_policy(&c, &docs, crate::group_policy::PolicyPatch { max_devices: Some(2), ..Default::default() }).unwrap();
    let plans = plan_change((&before, TODAY), (&after, TODAY), &Looks::new(), &[]);
    assert_eq!(plans.len(), 1, "Dora is in no group of it: {plans:?}");
    assert_eq!((plans[0].0.as_str(), &plans[0].1.steps[..]), (clara.as_str(), &[Work::Hand(Hand::Devices { count: 3, max: 2 })][..]));
    assert!(plan_change((&after, TODAY), (&after, TODAY), &Looks::new(), &[]).is_empty(), "asked once");
}

#[test]
fn a_second_mailbox_and_a_private_address_on_a_team_are_asked_about() {
    let mut ws = sample_with_groups();
    let ben = id(&ws, "ben");
    ws.set_role(&ben, Role::Admin).unwrap();
    let domain = ws.domains[0].name.clone();
    let mail = Place::Mail { server: "s".into() };
    let site = Place::Site { host: "a.example".into(), network: "n".into() };
    let boxes = [address(&ws, "ben"), format!("backup@{domain}"), format!("postmaster@{domain}")];
    let looks: Looks = [
        (mail.clone(), Ok(Seen { entries: boxes.iter().map(|b| entry(RefKind::Mailbox, b, Some(b))).collect(), outside: vec!["list all".into()], ..Seen::default() })),
        (site.clone(), Ok(Seen { entries: vec![entry(RefKind::SiteMember, "ben@private.example", Some("ben@private.example"))], ..Seen::default() })),
    ]
    .into();
    let plan = plan_removal(&ws, &ws.access, &looks, &[mail.clone(), site.clone()], &ben, &Choice::default(), 0).unwrap();
    for place in [&mail, &site] {
        assert!(plan.steps.contains(&Work::Hand(Hand::Unassigned { place: place.clone(), count: 1 })), "{place:?}: {plan:?}");
    }
    assert!(plan.steps.contains(&Work::Hand(Hand::MailForwarding { server: "s".into(), found: vec!["list all".into()] })));
    // once it is said whose it is, it goes with the rest
    ws.access.assign(&mail, Ref::new(RefKind::Mailbox, boxes[1].as_str(), ""), &ben, "", "", 0).unwrap();
    let plan = plan_removal(&ws, &ws.access, &looks, &[mail.clone()], &ben, &Choice::default(), 0).unwrap();
    assert_eq!(takes(&plan), [(&mail, vec![boxes[0].as_str(), boxes[1].as_str()])]);
}

#[test]
fn a_lost_device_of_somebody_with_mail_says_what_to_do_about_the_mail() {
    let mut ws = sample_with_groups();
    let clara = id(&ws, "clara");
    for person in &mut ws.people {
        person.mail.as_mut().unwrap().mailbox = Mailbox::Yes;
    }
    assert_eq!(plan_device(&ws, &clara, "").steps, [Work::Hand(Hand::DeviceMail { address: address(&ws, "clara") })]);
}

#[test]
fn whoever_leaves_the_group_of_a_place_is_tried_there_whatever_the_last_look_said() {
    let limits = Limits::default();
    let mut before = sample_with_groups();
    let (anna, dora) = (id(&before, "anna"), id(&before, "dora"));
    let emea = before.groups.groups.iter().find(|g| g.name == "EMEA").unwrap().id.clone();
    let site = Place::Site { host: "a.example".into(), network: "n".into() };
    before.access.bindings.push(crate::access::model::Binding { place: site.clone(), group: emea.clone() });
    let looks: Looks = [(site.clone(), Ok(Seen::default()))].into();
    let c = GroupCtx { actor: &anna, today: TODAY, limits: &limits };
    let mut after = before.clone();
    after.remove_member(&c, &emea, &dora).unwrap();
    let plans = plan_change((&before, TODAY), (&after, TODAY), &looks, &[site.clone()]);
    assert_eq!(plans[0].1.steps, [Work::Look { place: site, items: vec![] }]);
}

#[test]
fn the_deploy_keys_of_a_person_are_decided_on_and_never_taken_by_themselves() {
    let mut ws = sample_with_groups();
    let (ben, clara, anna) = (id(&ws, "ben"), id(&ws, "clara"), id(&ws, "anna"));
    let keys = Place::DeployKeys { host: "shop.example.org".into(), network: "main".into() };
    let seen = Seen { entries: vec![entry(RefKind::DeployKey, "k1", Some(&ben)), entry(RefKind::DeployKey, "k2", Some(&ben)), entry(RefKind::DeployKey, "k3", Some(&clara)), entry(RefKind::DeployKey, "k4", None)], ..Seen::default() };
    let looks: Looks = [(keys.clone(), Ok(seen))].into();
    let places = [keys.clone()];
    ws.people.iter_mut().find(|p| p.id == ben).unwrap().account = Some("ac-ben".into());
    let all = plan_removal(&ws, &ws.access, &looks, &places, &ben, &Choice::default(), 0).unwrap();
    assert_eq!(all.foreign.iter().map(|(_, e)| e.item.id.as_str()).collect::<Vec<_>>(), ["k1", "k2"], "both are asked about");
    assert_eq!(takes(&all), [(&keys, vec!["k1", "k2"])]);
    let one = Choice { spare: vec![Ref::new(RefKind::DeployKey, "k1", "")], ..Choice::default() };
    assert_eq!(takes(&plan_removal(&ws, &ws.access, &looks, &places, &ben, &one, 0).unwrap()), [(&keys, vec!["k2"])]);
    // A lost device asks the same, and a place that was not looked at yet is looked at.
    let sites = |looks| Sites { looks, places: &places, choice: &one };
    let lost = plan_lost(&ws, &ben, "Laptop", sites(&looks));
    assert_eq!((lost.foreign.len(), takes(&lost)), (2, vec![(&keys, vec!["k2"])]));
    assert!(plan_lost(&ws, &ben, "Laptop", sites(&Looks::default())).steps.contains(&Work::Look { place: keys.clone(), items: vec![] }));
    // Whoever never opened the workspace made none, and a change of a role asks for nothing.
    assert!(plan_removal(&ws, &ws.access, &Looks::default(), &places, &clara, &Choice::default(), 0).unwrap().steps.iter().all(|w| w.place() != Some(&keys)));
    let before = ws.clone();
    ws.set_role(&ben, Role::Member).unwrap();
    assert!(plan_change((&before, TODAY), (&ws, TODAY), &looks, &places).is_empty());
    // What they made is still known as theirs, also at a place that answers later, and the answer is in the log.
    let limits = Limits::default();
    let name = ws.person(&ben).unwrap().name.clone();
    let removal = crate::access::work::Removal { person: ben, successor: Some(anna.clone()), choice: one.clone() };
    ws.remove_with_access(&GroupCtx { actor: &anna, today: TODAY, limits: &limits }, &removal, &looks, &places, 0).unwrap();
    assert_eq!((ws.access.left_name("ac-ben"), ws.access.left_name("ac-clara")), (Some(name.as_str()), None));
    assert!(ws.access.log.iter().any(|event| event.act == crate::access::audit::Act::Spared && event.items.iter().any(|item| item.id == "k1")));
}

/// Ben, an administrator, left, and somebody new has his address and the same role: the mailbox under it is the new one's, the key that comes back
/// with an old copy of a server is still Ben's.
#[test]
fn a_new_person_with_an_old_address_does_not_bring_back_the_key_of_the_one_before() {
    let mut ws = sample_with_groups();
    let ben = ws.people.iter().position(|person| person.id == id(&ws, "ben")).unwrap();
    ws.people[ben].role = Role::Admin;
    let left = ws.people[ben].who();
    let places = [Place::Mail { server: "s".into() }, Place::Shell { server: "s".into() }];
    let now = |ws: &Workspace| places.each_ref().map(|place| wanted_who(ws, &ws.access, &left, place, TODAY));
    assert_eq!(now(&ws), [true, true], "as long as Ben is there");
    ws.people[ben].id = "person-99".to_string();
    assert_eq!(now(&ws), [true, false]);
}

#[test]
fn a_whole_account_ends_by_itself_only_when_it_was_one_persons() {
    let mut ws = sample_with_groups();
    let clara = id(&ws, "clara");
    let shell = Place::Shell { server: "s".into() };
    ws.access.holdings.push(Holding { person: clara.clone(), place: shell.clone(), item: Ref::new(RefKind::SshKey, "SHA256:clara", ""), device: String::new() });
    let account = |name: &str, usage: AccountUse, key: &str| crate::access::Account { name: name.into(), usage, keys: vec![key.into()], stops: crate::access::Stops::default() };
    let seen = Seen {
        entries: vec![entry(RefKind::SshKey, "SHA256:clara", None), entry(RefKind::SshKey, "SHA256:ben", None)],
        accounts: vec![account("clara", AccountUse::OnePerson, "SHA256:clara"), account("deploy", AccountUse::Shared, "SHA256:clara"), account("root", AccountUse::Ours, "SHA256:clara"), account("ben", AccountUse::OnePerson, "SHA256:ben")],
        ..Seen::default()
    };
    let looks: Looks = [(shell.clone(), Ok(seen))].into();
    let plan_of = |choice: &Choice| plan_removal(&ws, &ws.access, &looks, &[shell.clone()], &clara, choice, 0).unwrap();
    let plan = plan_of(&Choice::default());
    assert_eq!(takes(&plan), [(&shell, vec!["SHA256:clara", "clara"])], "the services of deploy go on, and nothing of root ends");
    let deploy = Ref::new(RefKind::ServerAccount, "deploy", "");
    assert_eq!(plan.shared, [(shell.clone(), deploy.clone())]);
    let all = plan_of(&Choice { everything: vec![(shell.clone(), deploy)], ..Choice::default() });
    assert_eq!(takes(&all), [(&shell, vec!["SHA256:clara", "clara", "deploy"])]);
    let lost = plan_device(&ws, &clara, "");
    assert!(takes(&lost).iter().all(|(_, items)| !items.contains(&"clara")), "a lost device ends no account");
}

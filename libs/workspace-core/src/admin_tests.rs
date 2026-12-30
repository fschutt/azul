//! The saved workspace: what may be added and what is refused, the permission table, the first
//! setup's pages and "Stop for now", saving and reading back, a broken file, a file of a newer
//! version, and the sample that the screenshots show.

use std::fs;

use azul_storage::testing::TempDir;

use crate::{
    admin_model::{
        load, path_in, sample, save, Action, ConnectPath, Install, Mailbox, NewServer, Onboarding, Page, Role, ServerRole, StepStatus, StorageAnswer,
        Workspace, FILE, FORMAT, PERMISSIONS,
    },
    dns_records::{DkimAlgorithm, DkimKey, State},
    limits::Limits,
    stalwart_plan::{StepId, StepState},
    words::Words,
};

fn new_server(host: &str) -> NewServer {
    NewServer { name: "Mail".to_string(), host: host.to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Mail] }
}

fn workspace_with_domain() -> Workspace {
    let mut workspace = Workspace::default();
    workspace.add_domain("example.org", &Limits::default()).unwrap();
    workspace
}

#[test]
fn a_new_workspace_is_empty_and_has_the_current_format() {
    let workspace = Workspace::default();
    assert!(workspace.is_empty());
    assert_eq!(workspace.format, FORMAT);
    assert_eq!(workspace.onboarding.page, Page::WebAddress);
}

#[test]
fn a_server_is_added_with_a_name_a_role_and_an_install_that_has_not_begun() {
    let mut workspace = Workspace::default();
    let added = workspace.add_server(new_server("203.0.113.7"), &Limits::default()).unwrap();
    let server = workspace.server(&added.id).unwrap();
    assert_eq!((server.host.as_str(), server.port, server.user.as_str()), ("203.0.113.7", 22, "root"));
    assert_eq!(server.roles, vec![ServerRole::Mail]);
    assert_eq!(server.install.next_to_run(), Some(StepId::Connect));
    assert!(server.key.is_none() && server.host_key.is_none());
    assert!(added.notes.is_empty());
}

#[test]
fn a_server_without_a_name_is_named_by_its_address_and_without_a_role_is_a_mail_server() {
    let mut workspace = Workspace::default();
    let new = NewServer { name: "  ".to_string(), roles: Vec::new(), ..new_server("Mail.Example.org") };
    let id = workspace.add_server(new, &Limits::default()).unwrap().id;
    let server = workspace.server(&id).unwrap();
    assert_eq!(server.name, "mail.example.org");
    assert_eq!(server.host, "mail.example.org");
    assert_eq!(server.roles, vec![ServerRole::Mail]);
}

#[test]
fn a_server_with_an_option_for_an_address_a_bad_user_or_port_zero_is_refused() {
    let mut workspace = Workspace::default();
    let limits = Limits::default();
    assert_eq!(workspace.add_server(new_server("-oProxyCommand=x"), &limits).unwrap_err().key, "azworkspace-ssh-host-invalid");
    let bad_user = NewServer { user: "a b".to_string(), ..new_server("203.0.113.7") };
    assert_eq!(workspace.add_server(bad_user, &limits).unwrap_err().key, "azworkspace-ssh-user-invalid");
    let bad_port = NewServer { port: 0, ..new_server("203.0.113.7") };
    assert_eq!(workspace.add_server(bad_port, &limits).unwrap_err().key, "azworkspace-ssh-port-invalid");
    assert!(workspace.servers.is_empty());
}

#[test]
fn the_same_server_cannot_be_added_twice_but_another_port_or_user_is_another_server() {
    let mut workspace = Workspace::default();
    let limits = Limits::default();
    workspace.add_server(new_server("203.0.113.7"), &limits).unwrap();
    let error = workspace.add_server(new_server("203.0.113.7"), &limits).unwrap_err();
    assert_eq!(error.key, "azworkspace-model-server-exists");
    assert!(workspace.add_server(NewServer { port: 2222, ..new_server("203.0.113.7") }, &limits).is_ok());
    assert!(workspace.add_server(NewServer { user: "deploy".to_string(), ..new_server("203.0.113.7") }, &limits).is_ok());
}

#[test]
fn a_long_name_is_cut_and_the_cut_is_said() {
    let mut workspace = Workspace::default();
    let long = NewServer { name: "n".repeat(200), ..new_server("203.0.113.7") };
    let added = workspace.add_server(long, &Limits::default()).unwrap();
    assert_eq!(workspace.server(&added.id).unwrap().name.chars().count(), 80);
    assert_eq!(added.notes.len(), 1);
    assert_eq!(added.notes[0].key, "azworkspace-limit-name");
}

#[test]
fn there_is_a_cap_on_servers_domains_and_people_and_it_is_said() {
    let limits = Limits { servers: 1, domains: 1, users: 1, ..Limits::default() };
    let mut workspace = Workspace::default();
    workspace.add_server(new_server("203.0.113.7"), &limits).unwrap();
    let error = workspace.add_server(new_server("203.0.113.8"), &limits).unwrap_err();
    assert_eq!((error.key.as_str(), error.get("max")), ("azworkspace-limit-servers", Some("1")));
    workspace.add_domain("example.org", &limits).unwrap();
    assert_eq!(workspace.add_domain("example.com", &limits).unwrap_err().key, "azworkspace-limit-domains");
    workspace.add_person_with_mail("Anna", "anna", "example.org", Role::Owner, &limits).unwrap();
    assert_eq!(workspace.add_person_with_mail("Ben", "ben", "example.org", Role::Member, &limits).unwrap_err().key, "azworkspace-limit-people");
}

#[test]
fn removing_a_server_frees_the_domains_and_the_setup_that_used_it() {
    let mut workspace = workspace_with_domain();
    let id = workspace.add_server(new_server("203.0.113.7"), &Limits::default()).unwrap().id;
    workspace.plan_mail_records("example.org", &id).unwrap();
    workspace.onboarding.server = Some(id.clone());
    assert!(workspace.remove_server(&id));
    assert!(workspace.domain("example.org").unwrap().mail_server.is_none());
    assert!(workspace.onboarding.server.is_none());
    assert!(!workspace.remove_server(&id), "the second removal finds nothing");
}

#[test]
fn a_domain_is_stored_in_lower_case_and_a_top_level_name_or_a_repeat_is_refused() {
    let mut workspace = Workspace::default();
    let limits = Limits::default();
    let id = workspace.add_domain("  Example.ORG. ", &limits).unwrap().id;
    assert_eq!(id, "example.org");
    assert!(workspace.domain("EXAMPLE.org").is_some());
    assert_eq!(workspace.add_domain("example.org", &limits).unwrap_err().key, "azworkspace-model-domain-exists");
    assert_eq!(workspace.add_domain("localhost", &limits).unwrap_err().key, "azworkspace-dc-no-zone");
    assert_eq!(workspace.add_domain("not a domain", &limits).unwrap_err().key, "azworkspace-dns-name-invalid");
    assert_eq!(workspace.domains.len(), 1);
}

#[test]
fn the_records_of_a_domain_come_from_its_server_and_its_keys_and_keep_what_was_checked() {
    let mut workspace = workspace_with_domain();
    let id = workspace.add_server(new_server("203.0.113.7"), &Limits::default()).unwrap().id;
    workspace.server_mut(&id).unwrap().ipv4 = Some("203.0.113.7".to_string());
    workspace.domain_mut("example.org").unwrap().dkim =
        vec![DkimKey { selector: "v1-rsa-1".to_string(), algorithm: DkimAlgorithm::Rsa, public_key: "AAAA".to_string() }];
    workspace.plan_mail_records("example.org", &id).unwrap();
    let domain = workspace.domain("example.org").unwrap();
    assert_eq!(domain.mail_server.as_deref(), Some(id.as_str()));
    assert!(domain.records.iter().any(|r| r.fqdn == "mail.example.org" && r.value == "203.0.113.7"));
    assert!(domain.records.iter().any(|r| r.fqdn == "v1-rsa-1._domainkey.example.org"));
    // a record that was found stays found when the list is built again
    workspace.domain_mut("example.org").unwrap().records[0].state = State::Found;
    let first = workspace.domain("example.org").unwrap().records[0].fqdn.clone();
    workspace.plan_mail_records("example.org", &id).unwrap();
    let again = &workspace.domain("example.org").unwrap().records[0];
    assert_eq!((again.fqdn.as_str(), &again.state), (first.as_str(), &State::Found));
}

#[test]
fn the_records_of_an_unknown_domain_or_server_say_what_is_unknown() {
    let mut workspace = workspace_with_domain();
    let error = workspace.plan_mail_records("example.org", "srv-9").unwrap_err();
    assert_eq!((error.key.as_str(), error.get("what")), ("azworkspace-model-unknown", Some("srv-9")));
    let id = workspace.add_server(new_server("203.0.113.7"), &Limits::default()).unwrap().id;
    assert_eq!(workspace.plan_mail_records("example.com", &id).unwrap_err().get("what"), Some("example.com"));
}

#[test]
fn a_person_gets_an_address_a_role_and_no_mailbox_yet() {
    let mut workspace = workspace_with_domain();
    let added = workspace.add_person_with_mail("Anna Example", " Anna.Example ", "example.org", Role::Owner, &Limits::default()).unwrap();
    let person = &workspace.people[0];
    assert_eq!((person.id.as_str(), person.address().as_deref()), (added.id.as_str(), Some("anna.example@example.org")));
    assert!(person.role == Role::Owner && !person.has_mailbox() && !person.may_have_mailbox());
    assert_eq!(workspace.person("Anna.Example@example.org").map(|found| &found.id), Some(&added.id), "the address names the same person");
}

#[test]
fn an_address_with_a_bad_local_part_a_bad_domain_or_a_repeat_is_refused() {
    let mut workspace = workspace_with_domain();
    let limits = Limits::default();
    for bad in ["", "a b", "a@b", ".a", "a.", "a..b", "ä", &"x".repeat(65)] {
        let error = workspace.add_person_with_mail("P", bad, "example.org", Role::Member, &limits).unwrap_err();
        assert_eq!(error.key, "azworkspace-model-local-part", "{bad:?}");
    }
    let error = workspace.add_person_with_mail("P", "pat", "not a domain", Role::Member, &limits).unwrap_err();
    assert_eq!(error.key, "azworkspace-dns-name-invalid");
    workspace.add_person_with_mail("P", "pat", "example.org", Role::Member, &limits).unwrap();
    let repeat = workspace.add_person_with_mail("Q", "PAT", "example.org", Role::Member, &limits).unwrap_err();
    assert_eq!(repeat.key, "azworkspace-model-person-exists");
    assert_eq!(workspace.people.len(), 1);
}

/// A person is a name and a role. The mail comes later, and only once.
#[test]
fn a_person_needs_no_domain_and_gets_an_address_later() {
    let limits = Limits::default();
    let mut workspace = Workspace::default();
    assert_eq!(workspace.add_person("  ", Role::Member, &limits).unwrap_err().key, "azworkspace-model-person-name");
    let ada = workspace.add_person("Ada", Role::Member, &limits).unwrap().id;
    let other = workspace.add_person("Ada", Role::Guest, &limits).unwrap().id;
    assert!(ada != other && !ada.contains('@') && workspace.person(&ada).unwrap().mail.is_none());
    workspace.give_mail(&ada, "ada", "", &limits).unwrap();
    assert_eq!((workspace.person(&ada).unwrap().address(), workspace.person(&ada).unwrap().mail.is_some()), (None, true), "there is no domain yet");
    workspace.add_domain("example.org", &limits).unwrap();
    workspace.give_mail(&ada, "adda", "example.org", &limits).unwrap();
    workspace.give_mail(&ada, "ada", "example.org", &limits).unwrap();
    assert_eq!(workspace.give_mail(&other, "ADA", "example.org", &limits).unwrap_err().key, "azworkspace-model-person-exists");
    workspace.people[0].mail.as_mut().unwrap().mailbox = Mailbox::Yes;
    assert_eq!(workspace.give_mail(&ada, "ada2", "example.org", &limits).unwrap_err().key, "azworkspace-model-has-mailbox");
    assert!(workspace.person(&ada).unwrap().is("Ada@Example.org") && !workspace.person(&other).unwrap().is(""));
    workspace.remove_domain("example.org").unwrap();
    assert_eq!(workspace.person(&ada).unwrap().address().as_deref(), Some("ada@example.org"), "the address stays and waits for its domain");
}

/// A file of before the ids names people by the address: nobody falls out of a group by it.
#[test]
fn people_without_an_id_get_one_when_the_file_is_read() {
    let (dir, limits) = (azul_storage::testing::TempDir::new("people-ids"), Limits::default());
    let saved = crate::groups_ops::sample_with_groups();
    let mut old = saved.clone();
    let named: Vec<(String, String)> = old.people.iter().map(|person| (person.id.clone(), person.address().unwrap())).collect();
    for person in &mut old.people {
        person.id.clear();
    }
    for one in &mut old.groups.memberships {
        for name in [&mut one.person, &mut one.added_by] {
            *name = named.iter().find(|(id, _)| id == name).map(|(_, address)| address.clone()).unwrap();
        }
    }
    save(dir.path(), &old, &limits).unwrap();
    let back = load(dir.path(), &limits).unwrap();
    assert!(back.notice.is_none() && back.workspace.people.iter().all(|person| person.id.starts_with("person-")));
    assert_eq!(back.workspace.groups.memberships.len(), saved.groups.memberships.len());
    for (_, address) in named {
        let groups = |workspace: &Workspace| workspace.groups_of(&address, crate::groups::Closure::Direct, 20_834);
        assert_eq!(groups(&back.workspace), groups(&saved), "{address}");
    }
}

#[test]
fn a_workspace_always_keeps_one_owner() {
    let mut workspace = workspace_with_domain();
    let limits = Limits::default();
    workspace.add_person_with_mail("A", "anna", "example.org", Role::Owner, &limits).unwrap();
    workspace.add_person_with_mail("B", "ben", "example.org", Role::Member, &limits).unwrap();
    assert_eq!(workspace.set_role("anna@example.org", Role::Admin).unwrap_err().key, "azworkspace-model-last-owner");
    assert_eq!(workspace.remove_person("anna@example.org").unwrap_err().key, "azworkspace-model-last-owner");
    workspace.set_role("ben@example.org", Role::Owner).unwrap();
    workspace.set_role("anna@example.org", Role::Admin).unwrap();
    workspace.remove_person("anna@example.org").unwrap();
    assert_eq!(workspace.people.len(), 1);
    assert_eq!(workspace.remove_person("nobody@example.org").unwrap_err().key, "azworkspace-model-unknown");
}

#[test]
fn the_last_owner_who_can_open_the_workspace_keeps_the_role() {
    let mut workspace = workspace_with_domain();
    let limits = Limits::default();
    workspace.add_person_with_mail("A", "anna", "example.org", Role::Owner, &limits).unwrap();
    let anna = workspace.people[0].id.clone();
    workspace.own("anna-key", Some(&anna)).unwrap();
    workspace.add_person_with_mail("B", "ben", "example.org", Role::Owner, &limits).unwrap();
    // Ben is an owner without an account: nobody could act after Anna
    assert_eq!(workspace.set_role("anna@example.org", Role::Member).unwrap_err().key, "azworkspace-model-last-owner-account");
    assert_eq!(workspace.remove_person("anna@example.org").unwrap_err().key, "azworkspace-model-last-owner-account");
    workspace.set_role("ben@example.org", Role::Member).unwrap();
    workspace.set_role("ben@example.org", Role::Owner).unwrap();
    workspace.people[1].account = Some("ben-key".to_string());
    workspace.set_role("anna@example.org", Role::Member).unwrap();
    assert_eq!(workspace.acting_role("ben@example.org"), Some(Role::Owner));
}

#[test]
fn a_workspace_that_names_an_account_is_claimed_by_nobody_else() {
    let mut workspace = Workspace::default();
    assert!(workspace.claim("anna-key"));
    assert_eq!((workspace.maker.as_deref(), workspace.acting_role("account:anna-key")), (Some("anna-key"), Some(Role::Owner)));
    assert!(!workspace.claim("carla-key"));
    assert_eq!(workspace.own("carla-key", None).unwrap_err().key, "azworkspace-own-taken");
    assert_eq!(workspace.acting_role("account:carla-key"), None);
}

/// Maria makes a workspace and adds Lena, who works for her: Lena is a member without an account, and Maria is the owner, with an entry or without.
#[test]
fn whoever_is_added_first_does_not_get_the_workspace() {
    let limits = Limits::default();
    let mut workspace = workspace_with_domain();
    workspace.maker = Some("maria-key".to_string());
    workspace.add_person_with_mail("Lena", "lena", "example.org", Role::Member, &limits).unwrap();
    assert_eq!((workspace.maker.as_deref(), workspace.people[0].account.as_deref()), (Some("maria-key"), None));
    assert_eq!((workspace.acting_role("account:maria-key"), workspace.acting_role("lena@example.org")), (Some(Role::Owner), Some(Role::Member)));
    // a person who has the role goes back: the one who made the workspace is still there
    workspace.set_role("lena@example.org", Role::Owner).unwrap();
    assert!(workspace.check_role("lena@example.org", Role::Member).is_ok());
    workspace.set_role("lena@example.org", Role::Member).unwrap();
    let c = crate::groups::GroupCtx { actor: "account:maria-key", today: 20_000, limits: &limits };
    assert!(workspace.check_removal(&c, "lena@example.org").is_ok());
    // her own entry
    assert_eq!(workspace.add_maker_with_mail("Lena", "lena", "example.org", &limits).unwrap_err().key, "azworkspace-model-person-exists");
    assert_eq!(workspace.maker.as_deref(), Some("maria-key"), "a refusal leaves the owner as she is");
    let maria = workspace.add_maker_with_mail("Maria", "maria", "example.org", &limits).unwrap().id;
    assert_eq!((workspace.maker.as_deref(), workspace.known_as("maria-key"), workspace.acting_role(&maria)), (None, maria.clone(), Some(Role::Owner)));
    assert_eq!(workspace.add_maker_with_mail("Eve", "eve", "example.org", &limits).unwrap_err().key, "azworkspace-own-taken");
    assert_eq!(workspace.maker_is("lena@example.org").unwrap_err().key, "azworkspace-own-taken");
    assert_eq!(workspace.people.len(), 2);
}

/// A workspace where the first person got the account of the one who made it: she takes it back, and nobody who is no owner becomes one that way.
#[test]
fn the_account_of_the_owner_comes_back_from_the_wrong_entry() {
    let limits = Limits::default();
    let mut workspace = workspace_with_domain();
    workspace.add_person_with_mail("Lena", "lena", "example.org", Role::Owner, &limits).unwrap();
    workspace.add_person_with_mail("Ben", "ben", "example.org", Role::Admin, &limits).unwrap();
    workspace.people[0].account = Some("maria-key".to_string());
    workspace.people[1].account = Some("ben-key".to_string());
    for account in ["ben-key", "nobody-key"] {
        assert_eq!(workspace.not_me(account).unwrap_err().key, "azworkspace-groups-not-allowed", "{account}");
    }
    workspace.people[0].member = Some("m1".to_string());
    assert_eq!(workspace.not_me("maria-key").unwrap_err().key, "azworkspace-people-not-me-shared");
    workspace.people[0].member = None;
    assert_eq!(workspace.not_me("maria-key").unwrap(), workspace.people[0].id);
    assert_eq!((workspace.maker.as_deref(), workspace.people[0].role, workspace.people[0].account.as_deref()), (Some("maria-key"), Role::Member, None));
    assert_eq!((workspace.acting_role("account:maria-key"), workspace.names_an_account()), (Some(Role::Owner), true));
    // and the other way round, for the entry that is hers; never the one of somebody with an account
    assert_eq!(workspace.maker_is("ben@example.org").unwrap_err().key, "azworkspace-own-taken");
    assert_eq!(workspace.maker.as_deref(), Some("maria-key"));
    workspace.maker_is("lena@example.org").unwrap();
    assert_eq!((workspace.known_as("maria-key"), workspace.people[0].role), (workspace.people[0].id.clone(), Role::Owner));
}

/// A file of an earlier version names no account: it is asked about, and it goes to nobody by itself.
#[test]
fn a_workspace_of_an_earlier_version_goes_to_an_owner_who_says_so_once() {
    let limits = Limits::default();
    let mut workspace = workspace_with_domain();
    assert!(!workspace.claim("anna-key"), "there is something in it");
    let mut without = workspace.clone();
    without.own("anna-key", None).unwrap();
    assert_eq!(without.acting_role("account:anna-key"), Some(Role::Owner));
    for (name, role) in [("anna", Role::Owner), ("ben", Role::Owner), ("carla", Role::Admin)] {
        workspace.add_person_with_mail(name, name, "example.org", role, &limits).unwrap();
    }
    let [anna, ben, carla] = ["anna", "ben", "carla"].map(|local| workspace.key_of(&format!("{local}@example.org")));
    assert_eq!(workspace.owners(), [anna.as_str(), ben.as_str()]);
    for person in [None, Some(carla.as_str()), Some("person-99")] {
        assert!(workspace.own("ben-key", person).is_err(), "{person:?}");
    }
    workspace.own("ben-key", Some(&ben)).unwrap();
    assert_eq!((workspace.known_as("ben-key"), workspace.people[0].account.clone()), (ben, None));
    assert_eq!(workspace.own("other-key", Some(&anna)).unwrap_err().key, "azworkspace-own-taken");
}

#[test]
fn the_permission_table_grows_with_the_role_and_every_action_has_a_least_role() {
    for action in [Action::Read, Action::Write, Action::ManagePeople, Action::ManageServers, Action::ManageOwners] {
        assert!(PERMISSIONS.iter().any(|(a, _)| *a == action), "{action:?} is not in the table");
        // whatever a role may do, a higher role may do
        for (lower, higher) in [(Role::Guest, Role::Member), (Role::Member, Role::Admin), (Role::Admin, Role::Owner)] {
            assert!(!lower.allows(action) || higher.allows(action));
        }
    }
    assert!(Role::Guest.allows(Action::Read) && !Role::Guest.allows(Action::Write));
    assert!(Role::Member.allows(Action::Write) && !Role::Member.allows(Action::ManagePeople));
    assert!(Role::Admin.allows(Action::ManageServers) && !Role::Admin.allows(Action::ManageOwners));
    assert!(Role::Owner.allows(Action::ManageOwners));
}

#[test]
fn the_install_goes_on_at_the_first_step_that_is_not_done() {
    let mut install = Install::default();
    assert_eq!(install.steps.len(), StepId::ALL.len());
    assert_eq!(install.next_to_run(), Some(StepId::Connect));
    install.set(StepId::Connect, StepStatus::Done(StepState::Unchanged));
    install.set(StepId::HostCheck, StepStatus::Done(StepState::Unchanged));
    install.set(StepId::Download, StepStatus::Failed(Words::new("azworkspace-ssh-timeout")));
    assert_eq!(install.next_to_run(), Some(StepId::Download));
    assert!(!install.finished());
    install.reset_unfinished();
    assert_eq!(install.status(StepId::Download), &StepStatus::Pending);
    assert_eq!(install.status(StepId::Connect), &StepStatus::Done(StepState::Unchanged), "a step that was done stays done");
    for step in StepId::ALL {
        install.set(step, StepStatus::Done(StepState::Changed));
    }
    assert!(install.finished());
}

#[test]
fn the_pages_are_ten_numbered_from_one_and_the_chapters_cover_them_in_order() {
    assert_eq!(Page::ALL.len(), 10);
    for (i, page) in Page::ALL.iter().enumerate() {
        assert_eq!(page.number(), i + 1);
        assert_eq!(Page::from_number(i + 1), *page);
    }
    assert_eq!(Page::from_number(0), Page::WebAddress);
    assert_eq!(Page::from_number(99), Page::Done);
    let chapters: Vec<_> = Page::ALL.iter().map(|p| p.chapter()).collect();
    for pair in chapters.windows(2) {
        let index = |c| crate::admin_model::Chapter::ALL.iter().position(|&x| x == c).unwrap();
        assert!(index(pair[0]) <= index(pair[1]), "the chapters of the rail run in order");
    }
    assert_eq!(chapters.first(), crate::admin_model::Chapter::ALL.first());
    assert_eq!(chapters.last(), crate::admin_model::Chapter::ALL.last());
}

#[test]
fn a_file_that_stands_on_a_page_that_is_gone_opens_on_the_first_one() {
    for gone in ["Welcome", "Goal", "Storage"] {
        let mut file = serde_json::to_value(Onboarding { domain: "example.org".to_string(), ..Onboarding::default() }).unwrap();
        file["page"] = gone.into();
        file["furthest"] = gone.into();
        file["goal"] = "Mail".into();
        file["storage"]["skipped"] = true.into();
        let read: Onboarding = serde_json::from_value(file).unwrap();
        assert_eq!((read.page, read.furthest), (Page::WebAddress, Page::WebAddress), "{gone}");
        assert_eq!(read.domain, "example.org", "every answer is still there");
    }
}

#[test]
fn next_and_back_walk_the_pages_and_the_furthest_page_is_kept() {
    let mut setup = Onboarding::default();
    assert_eq!(setup.resume_page(), None, "nothing begun: no welcome back");
    setup.next();
    setup.next();
    assert_eq!(setup.page, Page::Key);
    setup.back();
    setup.back();
    setup.back();
    assert_eq!(setup.page, Page::WebAddress, "back stays on the first page");
    assert_eq!(setup.furthest, Page::Key);
    setup.go_to(Page::Key);
    assert_eq!(setup.page, Page::Key);
    setup.go_to(Page::Install);
    assert_eq!(setup.page, Page::Key, "a page not reached yet cannot be jumped to");
}

#[test]
fn stop_for_now_keeps_every_answer_and_welcome_back_offers_the_page() {
    let mut setup = Onboarding { domain: "example.org".to_string(), ..Onboarding::default() };
    for _ in 0..3 {
        setup.next();
    }
    setup.stop();
    assert!(setup.stopped);
    assert_eq!(setup.resume_page(), Some(Page::Fingerprint));
    // the answers survive a save and a read
    let dir = TempDir::new("model-stop");
    let mut workspace = Workspace { onboarding: setup.clone(), ..Workspace::default() };
    workspace.name = "x".to_string();
    save(dir.path(), &workspace, &Limits::default()).unwrap();
    let back = load(dir.path(), &Limits::default()).unwrap().workspace;
    assert_eq!(back.onboarding, setup);
    // going on clears the stop
    let mut resumed = back.onboarding;
    resumed.next();
    assert!(!resumed.stopped);
}

#[test]
fn start_again_clears_the_answers_and_neither_the_servers_nor_the_storage_of_the_backup() {
    let mut workspace = workspace_with_domain();
    workspace.add_server(new_server("203.0.113.7"), &Limits::default()).unwrap();
    workspace.onboarding.domain = "example.org".to_string();
    workspace.onboarding.next();
    let storage = StorageAnswer { server: "storage.example.org".to_string(), drive: "team-drive".to_string() };
    workspace.onboarding.storage = storage.clone();
    workspace.onboarding.restart();
    assert_eq!(workspace.onboarding, Onboarding { storage, ..Onboarding::default() });
    assert_eq!(workspace.servers.len(), 1);
    assert_eq!(workspace.domains.len(), 1);
}

#[test]
fn the_last_page_finishes_the_setup_and_there_is_no_welcome_back_after() {
    let mut setup = Onboarding::default();
    for _ in 0..8 {
        setup.next();
    }
    assert_eq!((setup.page, setup.finished), (Page::FirstAddress, false));
    setup.next();
    assert_eq!((setup.page, setup.finished), (Page::Done, true));
    setup.next();
    assert_eq!(setup.page, Page::Done);
    assert_eq!(setup.resume_page(), None);
}

#[test]
fn a_first_start_has_no_file_and_loads_empty_without_a_notice() {
    let dir = TempDir::new("model-first");
    let loaded = load(dir.path(), &Limits::default()).unwrap();
    assert!(loaded.workspace.is_empty());
    assert!(loaded.notice.is_none());
}

#[test]
fn a_saved_workspace_reads_back_the_same_and_its_file_is_for_its_owner_only() {
    let dir = TempDir::new("model-save");
    let workspace = sample();
    save(dir.path(), &workspace, &Limits::default()).unwrap();
    let loaded = load(dir.path(), &Limits::default()).unwrap();
    assert_eq!(loaded.workspace, workspace);
    assert!(loaded.notice.is_none());
    assert!(!dir.path().join(format!("{FILE}.new")).exists(), "the new file was renamed over the old one");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(path_in(dir.path())).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn saving_again_replaces_the_file_whole() {
    let dir = TempDir::new("model-resave");
    let mut workspace = sample();
    save(dir.path(), &workspace, &Limits::default()).unwrap();
    workspace.name = "another".to_string();
    save(dir.path(), &workspace, &Limits::default()).unwrap();
    assert_eq!(load(dir.path(), &Limits::default()).unwrap().workspace.name, "another");
}

#[test]
fn a_file_that_does_not_read_is_put_aside_never_deleted_and_the_user_is_told() {
    let dir = TempDir::new("model-broken");
    fs::write(path_in(dir.path()), b"{ this is not json").unwrap();
    let loaded = load(dir.path(), &Limits::default()).unwrap();
    assert!(loaded.workspace.is_empty());
    let notice = loaded.notice.expect("a notice");
    assert_eq!(notice.key, "azworkspace-model-unreadable");
    let aside = dir.path().join(format!("{FILE}.broken"));
    assert_eq!(fs::read(&aside).unwrap(), b"{ this is not json");
    assert_eq!(notice.get("path"), Some(aside.display().to_string().as_str()));
    assert!(!path_in(dir.path()).exists());
}

#[test]
fn a_file_of_the_right_shape_but_the_wrong_content_is_put_aside_too() {
    let dir = TempDir::new("model-shape");
    fs::write(path_in(dir.path()), br#"{"format": 1, "servers": "none"}"#).unwrap();
    let loaded = load(dir.path(), &Limits::default()).unwrap();
    assert!(loaded.notice.is_some());
    assert!(dir.path().join(format!("{FILE}.broken")).exists());
}

#[test]
fn a_file_of_a_newer_version_is_refused_and_left_alone() {
    let dir = TempDir::new("model-newer");
    let text = format!(r#"{{"format": {}, "servers": []}}"#, FORMAT + 1);
    fs::write(path_in(dir.path()), &text).unwrap();
    let error = load(dir.path(), &Limits::default()).unwrap_err();
    assert_eq!(error.key, "azworkspace-model-newer");
    assert_eq!(fs::read_to_string(path_in(dir.path())).unwrap(), text, "an older build must not touch it");
}

#[test]
fn a_file_over_the_cap_is_put_aside_not_read_into_memory_as_a_workspace() {
    let dir = TempDir::new("model-big");
    fs::write(path_in(dir.path()), vec![b' '; 5000]).unwrap();
    let limits = Limits { saved_file_bytes: 1000, ..Limits::default() };
    let loaded = load(dir.path(), &limits).unwrap();
    assert_eq!(loaded.notice.unwrap().key, "azworkspace-model-too-big");
    assert!(dir.path().join(format!("{FILE}.broken")).exists());
}

#[test]
fn a_workspace_over_the_cap_is_not_saved_and_the_old_file_stays() {
    let dir = TempDir::new("model-too-big");
    let workspace = sample();
    save(dir.path(), &workspace, &Limits::default()).unwrap();
    let before = fs::read(path_in(dir.path())).unwrap();
    let limits = Limits { saved_file_bytes: 100, ..Limits::default() };
    assert_eq!(save(dir.path(), &workspace, &limits).unwrap_err().key, "azworkspace-model-too-big");
    assert_eq!(fs::read(path_in(dir.path())).unwrap(), before);
}

#[test]
fn a_newer_file_with_more_fields_is_still_read_by_ignoring_what_it_does_not_know() {
    let dir = TempDir::new("model-extra");
    let mut value = serde_json::to_value(sample()).unwrap();
    value["a_field_of_the_future"] = serde_json::json!({"x": 1});
    fs::write(path_in(dir.path()), serde_json::to_vec(&value).unwrap()).unwrap();
    let loaded = load(dir.path(), &Limits::default()).unwrap();
    assert!(loaded.notice.is_none());
    assert_eq!(loaded.workspace, sample());
}

#[test]
fn nothing_secret_is_in_the_saved_text() {
    let mut workspace = sample();
    // a server with a key file: the model holds the file's name and the public half, never the key
    let dir = TempDir::new("model-keys");
    let key = crate::ssh_keys::generate_and_store(&dir.path().join("keys"), "mail").unwrap();
    let id = workspace.servers[0].id.clone();
    workspace.server_mut(&id).unwrap().key = Some(key.clone());
    let text = serde_json::to_string(&workspace).unwrap();
    assert!(!text.contains("PRIVATE KEY"));
    assert!(!text.contains("password") && !text.contains("secret"));
    let private = fs::read_to_string(&key.path).unwrap();
    let body: String = private.lines().filter(|l| !l.starts_with("-----")).collect();
    assert!(!text.contains(&body[..40]), "the private key's text is not in the saved workspace");
}

#[test]
fn the_sample_is_a_finished_company_on_documentation_addresses() {
    let workspace = sample();
    assert_eq!(workspace.name, "example.org");
    assert!(workspace.onboarding.finished);
    assert_eq!(workspace.servers.len(), 1);
    let server = &workspace.servers[0];
    assert!(server.install.finished());
    assert_eq!(server.ipv4.as_deref(), Some("203.0.113.7"), "RFC 5737 documentation range");
    let domain = workspace.domain("example.org").unwrap();
    assert_eq!(domain.path, ConnectPath::Connect);
    assert!(!domain.records.is_empty());
    assert!(domain.records.iter().all(|r| r.state == State::Found));
    assert!(workspace.people.iter().any(|p| p.role == Role::Owner));
    assert!(workspace.people.iter().all(|p| p.has_mailbox() && p.address().is_some_and(|address| address.ends_with("@example.org"))));
}

#[test]
fn the_sample_stays_inside_every_cap_and_every_id_is_unique() {
    let workspace = sample();
    let limits = Limits::default();
    assert!(workspace.servers.len() <= limits.servers && workspace.people.len() <= limits.users);
    let mut ids: Vec<&str> = workspace.servers.iter().map(|s| s.id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), workspace.servers.len());
    assert!(serde_json::to_vec(&workspace).unwrap().len() < 64 * 1024);
}

#[test]
fn the_saved_file_starts_with_its_header_and_reads_back() {
    let dir = TempDir::new("model-header");
    save(dir.path(), &Workspace::default(), &Limits::default()).unwrap();
    let text = fs::read_to_string(path_in(dir.path())).unwrap();
    let first = text.lines().nth(1).unwrap_or_default().trim();
    assert!(first.starts_with("\"header\""), "the header is the first member: {first}");
    assert!(text.contains("\"magic\": \"AZX3\"") && text.contains("\"suite\": 0"), "{text}");
    assert_eq!(load(dir.path(), &Limits::default()).unwrap().workspace, Workspace::default());
}

#[test]
fn a_file_under_a_suite_this_version_does_not_know_is_refused_with_its_number_and_left_alone() {
    let dir = TempDir::new("model-suite");
    save(dir.path(), &Workspace::default(), &Limits::default()).unwrap();
    let path = path_in(dir.path());
    let text = fs::read_to_string(&path).unwrap().replace("\"suite\": 0", "\"suite\": 7");
    fs::write(&path, text).unwrap();
    let words = load(dir.path(), &Limits::default()).unwrap_err();
    assert_eq!((words.key.as_str(), words.get("suite")), ("azworkspace-record-unknown-suite", Some("7")));
    assert!(path.exists(), "the file is not moved aside: it may be a newer one");
}

#[test]
fn a_file_without_a_header_is_an_old_one_and_loads() {
    let dir = TempDir::new("model-no-header");
    let mut value = serde_json::to_value(Workspace::default()).unwrap();
    value.as_object_mut().unwrap().remove("header");
    fs::write(path_in(dir.path()), serde_json::to_vec(&value).unwrap()).unwrap();
    let loaded = load(dir.path(), &Limits::default()).unwrap();
    assert!(loaded.notice.is_none());
    assert_eq!(loaded.workspace.header.magic, "AZX3");
}

#[test]
fn a_pinned_host_key_is_kept_with_both_fingerprints_and_an_exception_is_kept_with_its_reason() {
    let mut workspace = Workspace::default();
    let id = workspace.add_server(new_server("203.0.113.7"), &Limits::default()).unwrap().id;
    let pair = crate::ssh_keys::generate("host").unwrap();
    let mut parts = pair.public_line.split_whitespace();
    let (algorithm, blob) = (parts.next().unwrap().to_string(), parts.next().unwrap().to_string());
    let key = crate::ssh::HostKey { line: format!("203.0.113.7 {algorithm} {blob}"), algorithm, fingerprint: pair.fingerprint.clone() };
    workspace.pin_host_key(&id, &key).unwrap();
    let rule = crate::policy::peer_rule("203.0.113.7", &[], "an old box", "anna", 10, &Limits::default()).unwrap();
    workspace.set_kex_rule(&id, Some(rule.clone())).unwrap();
    let dir = TempDir::new("model-pin");
    save(dir.path(), &workspace, &Limits::default()).unwrap();
    let back = load(dir.path(), &Limits::default()).unwrap().workspace;
    let server = back.server(&id).unwrap();
    assert_eq!(server.host_key.as_deref(), Some(pair.fingerprint.as_str()));
    assert!(server.host_key_record.as_ref().unwrap().matches(&key));
    assert_eq!(server.kex_rule.as_ref(), Some(&rule));
    back.clone().set_kex_rule(&id, None).unwrap();
    assert_eq!(workspace.pin_host_key("nobody", &key).unwrap_err().key, "azworkspace-model-unknown");
    assert_eq!(workspace.set_kex_rule("nobody", None).unwrap_err().key, "azworkspace-model-unknown");
}

/// S653: the saved workspace names the servers and the people of its owner.
#[cfg(unix)]
#[test]
fn the_saved_workspace_is_0600_in_a_folder_of_0700_under_umask_002() {
    use azul_storage::testing::{mode_bits, under_umask_002};

    under_umask_002(
        module_path!(),
        "the_saved_workspace_is_0600_in_a_folder_of_0700_under_umask_002",
        |base| {
            let dir = base.join("share").join("workspace");
            save(&dir, &Workspace::default(), &Limits::default()).unwrap();
            assert_eq!(mode_bits(&path_in(&dir)), 0o600, "the workspace file");
            assert_eq!(mode_bits(&dir), 0o700, "its folder");
            assert_eq!(mode_bits(dir.parent().unwrap()), 0o700, "the folder above it");
        },
    );
}

/// Second review: a file that was there and could not be read opened an empty workspace, and the next save replaced it.
#[test]
fn a_file_that_cannot_be_read_now_opens_nothing_and_is_not_saved_over() {
    let dir = TempDir::new("model-not-read");
    // a folder in its place stands in for a file without rights: the user of the tests may be root, who reads everything
    fs::create_dir(path_in(dir.path())).unwrap();
    assert_eq!(load(dir.path(), &Limits::default()).unwrap_err().key, "azworkspace-model-not-read");
    assert!(path_in(dir.path()).is_dir());
}

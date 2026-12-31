//! Copying a mailbox to a new account, between two servers in memory.

use std::collections::BTreeMap;

use super::*;
use crate::{
    folders::ServerMailbox,
    sync::{MessageMeta, Selected},
    testutil::{MailFolder, TempDir},
};

fn message(n: u32, with_id: bool) -> Vec<u8> {
    let id = if with_id { format!("Message-ID: <m{n}@example.org>\r\n") } else { String::new() };
    format!(
        "{id}Date: Wed, 30 Sep 2026 10:42:00 +0200\r\nFrom: Ada <ada@example.org>\r\nTo: ben@example.org\r\n\
         Subject: Message {n}\r\n\r\nBody {n}\r\n"
    )
    .into_bytes()
}

/// A message of the server in memory: its flags, its date, its bytes.
type Held = (Vec<String>, i64, Vec<u8>);
/// A folder of it: the attributes, and the messages by UID.
type Folder = (Vec<String>, BTreeMap<u32, Held>);

#[derive(Default)]
struct Mem {
    /// Server name to folder.
    folders: BTreeMap<String, Folder>,
    open: String,
    /// Refuse to file a message whose body holds this.
    refuse: Option<String>,
    /// How many messages were filed.
    filed: usize,
}

impl Mem {
    fn with(mut self, name: &str, attributes: &[&str], messages: &[(u32, bool)]) -> Mem {
        let items = messages
            .iter()
            .map(|(n, with_id)| (*n, (vec![String::from("\\Seen")], 1_790_000_000 + i64::from(*n), message(*n, *with_id))))
            .collect();
        self.folders.insert(name.to_string(), (attributes.iter().map(|a| a.to_string()).collect(), items));
        self
    }

    fn subjects(&self, name: &str) -> Vec<String> {
        self.folders[name]
            .1
            .values()
            .filter_map(|(_, _, bytes)| crate::message::parse_view(bytes).map(|v| v.subject))
            .collect()
    }
}

impl MailSource for Mem {
    fn list(&mut self) -> Result<Vec<ServerMailbox>, SyncError> {
        Ok(self
            .folders
            .iter()
            .map(|(name, (attributes, _))| ServerMailbox {
                name: name.clone(),
                delimiter: Some(String::from("/")),
                attributes: attributes.clone(),
            })
            .collect())
    }

    fn select(&mut self, name: &str) -> Result<Selected, SyncError> {
        let folder = self.folders.get(name).ok_or_else(|| SyncError::Protocol(format!("no folder {name}")))?;
        self.open = name.to_string();
        Ok(Selected { uidvalidity: 1, uid_next: None, exists: folder.1.len() as u32 })
    }

    fn search_from(&mut self, first: u32) -> Result<Vec<u32>, SyncError> {
        Ok(self.folders[&self.open].1.keys().copied().filter(|u| *u >= first).collect())
    }

    fn fetch_meta(&mut self, uids: &[u32]) -> Result<Vec<MessageMeta>, SyncError> {
        Ok(uids
            .iter()
            .filter_map(|u| {
                let (flags, date, bytes) = self.folders[&self.open].1.get(u)?;
                Some(MessageMeta { uid: *u, size: Some(bytes.len() as u64), flags: flags.clone(), internal_date: Some(*date) })
            })
            .collect())
    }

    fn fetch_bodies(&mut self, uids: &[u32]) -> Result<Vec<(u32, Vec<u8>)>, SyncError> {
        Ok(uids
            .iter()
            .filter_map(|u| self.folders[&self.open].1.get(u).map(|(_, _, bytes)| (*u, bytes.clone())))
            .collect())
    }

    fn create_folder(&mut self, name: &str) -> Result<(), SyncError> {
        self.folders.entry(name.to_string()).or_default();
        Ok(())
    }

    fn append(&mut self, name: &str, bytes: &[u8], flags: &[&str], date: Option<i64>) -> Result<(), SyncError> {
        if let Some(word) = &self.refuse {
            if String::from_utf8_lossy(bytes).contains(word.as_str()) {
                return Err(SyncError::Protocol(String::from("over quota")));
            }
        }
        let folder = self.folders.get_mut(name).ok_or_else(|| SyncError::Protocol(format!("no folder {name}")))?;
        let uid = folder.1.keys().max().map_or(1, |u| u + 1);
        folder.1.insert(uid, (flags.iter().map(|f| f.to_string()).collect(), date.unwrap_or(0), bytes.to_vec()));
        self.filed += 1;
        Ok(())
    }
}

fn no_progress() -> impl FnMut(&str, u64) -> bool {
    |_, _| true
}

fn journal_store(name: &str) -> (TempDir, MailStore) {
    let dir = TempDir::new(name);
    let store = MailStore::new(dir.folder());
    (dir, store)
}

#[test]
fn every_folder_is_copied_by_its_task_with_its_flags_and_dates() {
    let (_dir, store) = journal_store("migrate-all");
    let mut old = Mem::default()
        .with("INBOX", &[], &[(1, true), (2, true)])
        .with("Sent Items", &["\\Sent"], &[(1, true)])
        .with("Receipts", &[], &[(1, true)]);
    let mut new = Mem::default().with("INBOX", &[], &[]).with("Sent", &["\\Sent"], &[]);
    let report = copy_all(&mut old, &mut new, &store, &BTreeMap::new(), &mut no_progress()).unwrap();
    assert_eq!((report.copied, report.skipped), (4, 0), "{report:?}");
    assert_eq!(report.folders_made, vec![String::from("Receipts")]);
    assert_eq!(new.subjects("INBOX"), vec![String::from("Message 1"), String::from("Message 2")]);
    assert_eq!(new.subjects("Sent"), vec![String::from("Message 1")], "Sent Items is the new Sent by its task");
    assert_eq!(new.subjects("Receipts"), vec![String::from("Message 1")], "a folder the new account lacked is made");
    let (flags, date, _) = &new.folders["INBOX"].1[&1];
    assert_eq!((flags.as_slice(), *date), ([String::from("\\Seen")].as_slice(), 1_790_000_001));
}

#[test]
fn a_run_that_is_made_again_copies_nothing_twice() {
    let (_dir, store) = journal_store("migrate-twice");
    let mut old = Mem::default().with("INBOX", &[], &[(1, true), (2, true), (3, false)]);
    let mut new = Mem::default().with("INBOX", &[], &[]);
    let first = copy_all(&mut old, &mut new, &store, &BTreeMap::new(), &mut no_progress()).unwrap();
    assert_eq!(first.copied, 3);
    let second = copy_all(&mut old, &mut new, &store, &BTreeMap::new(), &mut no_progress()).unwrap();
    assert_eq!((second.copied, second.skipped), (0, 3), "{second:?}");
    assert_eq!(new.filed, 3);
}

#[test]
fn mail_the_new_folder_has_already_is_not_copied() {
    let (_dir, store) = journal_store("migrate-existing");
    let mut old = Mem::default().with("INBOX", &[], &[(1, true), (2, true)]);
    let mut new = Mem::default().with("INBOX", &[], &[]);
    let mut existing: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    existing.entry(String::from("inbox")).or_default().insert(message_key(&message(1, true)));
    let report = copy_all(&mut old, &mut new, &store, &existing, &mut no_progress()).unwrap();
    assert_eq!((report.copied, report.skipped), (1, 1));
    assert_eq!(new.subjects("INBOX"), vec![String::from("Message 2")]);
}

#[test]
fn the_local_copy_of_the_new_account_says_which_messages_it_has() {
    use crate::store::{index_key, index_to_jsonl, state_key, FolderState, IndexEntry};
    let (_dir, store) = journal_store("migrate-existing-ids");
    let keep = |folder: &str, entries: &[IndexEntry]| {
        store.put(&state_key(folder), FolderState::create(folder, folder, 1).to_json().as_bytes()).unwrap();
        store.put(&index_key(folder), index_to_jsonl(entries).as_bytes()).unwrap();
    };
    let entry = |uid: u32, id: &str| IndexEntry {
        uid,
        message_id: id.to_string(),
        path: format!("mail/inbox/2026/09/{uid}.eml"),
        ..IndexEntry::default()
    };
    keep("inbox", &[entry(1, "a@example.org"), entry(2, ""), entry(3, "b@example.org")]);
    keep("sent", &[entry(1, "")]);
    // The message without an ID is known by its bytes, as the copy keys it; the file of the other folder's is not there.
    let bare = message(2, false);
    store.put("mail/inbox/2026/09/2.eml", &bare).unwrap();
    let existing = existing_ids(&store);
    assert_eq!(
        existing.get("inbox").cloned().unwrap_or_default(),
        BTreeSet::from([
            String::from("id:a@example.org"),
            String::from("id:b@example.org"),
            message_key(&bare)
        ]),
        "a message is known by the key the copy uses: {existing:?}"
    );
    assert!(!existing.contains_key("sent"), "a message whose file is gone says nothing: {existing:?}");
    assert!(existing_ids(&journal_store("migrate-existing-none").1).is_empty());
}

#[test]
fn a_run_that_is_stopped_is_picked_up_where_it_ended() {
    let (_dir, store) = journal_store("migrate-stop");
    let many: Vec<(u32, bool)> = (1..=60).map(|n| (n, true)).collect();
    let mut old = Mem::default().with("INBOX", &[], &many);
    let mut new = Mem::default().with("INBOX", &[], &[]);
    // Stop after the first batch of 25.
    let mut stop = |_: &str, done: u64| done < 25;
    let first = copy_all(&mut old, &mut new, &store, &BTreeMap::new(), &mut stop).unwrap();
    assert_eq!(first.copied, 25);
    // The journal is on disk: another process, the same result.
    let again = copy_all(&mut old, &mut new, &store, &BTreeMap::new(), &mut no_progress()).unwrap();
    assert_eq!((again.copied, again.skipped), (35, 25), "{again:?}");
    assert_eq!(new.subjects("INBOX").len(), 60);
}

#[test]
fn a_message_the_new_account_refuses_is_reported_and_the_rest_goes_on() {
    let (_dir, store) = journal_store("migrate-refused");
    let mut old = Mem::default().with("INBOX", &[], &[(1, true), (2, true), (3, true)]);
    let mut new = Mem::default().with("INBOX", &[], &[]);
    new.refuse = Some(String::from("Body 2"));
    let report = copy_all(&mut old, &mut new, &store, &BTreeMap::new(), &mut no_progress()).unwrap();
    assert_eq!(report.copied, 2);
    assert_eq!(report.failed.len(), 1);
    assert!(report.failed[0].contains("over quota"), "{report:?}");
    // The refused one is tried again by the next run, once the new account takes it.
    new.refuse = None;
    let again = copy_all(&mut old, &mut new, &store, &BTreeMap::new(), &mut no_progress()).unwrap();
    assert_eq!((again.copied, again.skipped), (1, 2), "{again:?}");
}

#[test]
fn a_journal_that_cannot_be_read_is_an_error_and_is_left_alone() {
    let (_dir, store) = journal_store("migrate-bad-journal");
    store.put(JOURNAL_FILE, b"{ nope").unwrap();
    let mut old = Mem::default().with("INBOX", &[], &[(1, true)]);
    let mut new = Mem::default().with("INBOX", &[], &[]);
    let refused = copy_all(&mut old, &mut new, &store, &BTreeMap::new(), &mut no_progress());
    assert!(matches!(refused, Err(SyncError::Storage(_))), "{refused:?}");
    assert_eq!(store.get(JOURNAL_FILE).unwrap(), b"{ nope");
    assert_eq!(new.filed, 0);
}

#[test]
fn a_message_is_the_same_message_by_its_id_else_by_what_tells_it_from_another() {
    assert_eq!(message_key(&message(1, true)), "id:m1@example.org");
    let a = message_key(&message(1, false));
    assert!(a.contains("Ada") && a.contains("Message 1"), "{a}");
    assert_ne!(message_key(&message(1, false)), message_key(&message(2, false)));
}

#[test]
fn pull_is_the_default_and_every_method_has_its_word() {
    assert_eq!(Method::default(), Method::Pull);
    for method in Method::ALL {
        assert_eq!(Method::of_word(method.word()), Some(method));
        assert!(method.beta());
    }
    assert_eq!(Method::of_word(" pull "), Some(Method::Pull));
    assert_eq!(Method::of_word("carrier-pigeon"), None);
    assert_eq!(Method::GmailForwarding.needs_app(), Some(Provider::Google));
    assert_eq!(Method::GraphForwarding.needs_app(), Some(Provider::Microsoft));
    assert_eq!(Method::Pull.needs_app(), None);
}

#[test]
fn an_app_file_names_the_provider_and_the_id_and_may_name_a_tenant_and_a_redirect() {
    let microsoft = r#"{ "provider": "Microsoft", "client_id": " 1234-abcd ", "tenant": "common", "redirect": "http://localhost:8765", "extra": [1] }"#;
    let app = AppSettings::parse(microsoft, Provider::Microsoft).unwrap();
    assert_eq!(app.client_id, "1234-abcd");
    assert_eq!(app.tenant.as_deref(), Some("common"));
    assert_eq!(app.redirect.as_deref(), Some("http://localhost:8765"));
    // The application ID is the same word; tenant and redirect may be left out.
    let google = AppSettings::parse(r#"{ "provider": "google", "application_id": "abc.apps.example" }"#, Provider::Google).unwrap();
    assert_eq!((google.client_id.as_str(), google.tenant, google.redirect), ("abc.apps.example", None, None));
    for (bad, why) in [
        (r#"{ "provider": "google", "client_id": "x" }"#, "another provider's file"),
        (r#"{ "provider": "microsoft" }"#, "no ID"),
        (r#"{ "provider": "microsoft", "client_id": "a b" }"#, "a space in the ID"),
        (r#"{ "provider": "microsoft", "client_id": "x", "tenant": "a/b" }"#, "a bad tenant"),
        (r#"{ "provider": "microsoft", "client_id": "x", "redirect": "ftp://x" }"#, "a bad redirect"),
        ("not json", "no JSON"),
    ] {
        assert!(AppSettings::parse(bad, Provider::Microsoft).is_err(), "{why}");
    }
}

#[test]
fn the_files_are_where_the_drive_keeps_the_mail_settings() {
    assert_eq!(Provider::Microsoft.file(), ".azlin/mail/settings/microsoft.json");
    assert_eq!(Provider::Google.file(), ".azlin/mail/settings/google.json");
}

#[test]
fn the_drives_file_comes_first_then_the_pasted_id_and_a_bad_file_is_passed_over_with_its_reason() {
    let dir = TempDir::new("migrate-app-ids");
    let drive = dir.0.clone();
    let put = |provider: Provider, text: &[u8]| {
        let path = drive.join(provider.file());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let pasted = AppIds { google: Some(String::from(" pasted-google ")), microsoft: Some(String::from("pasted-ms")) };
    // No file: the pasted ID.
    let (app, problem) = app_for(Provider::Microsoft, Some(drive.as_path()), &pasted);
    assert_eq!((app.map(|a| a.client_id), problem), (Some(String::from("pasted-ms")), None));
    // The drive has one: it wins.
    put(Provider::Microsoft, br#"{ "provider": "microsoft", "client_id": "from-the-drive" }"#);
    assert_eq!(app_for(Provider::Microsoft, Some(drive.as_path()), &pasted).0.unwrap().client_id, "from-the-drive");
    assert_eq!(app_for(Provider::Google, Some(drive.as_path()), &pasted).0.unwrap().client_id, "pasted-google", "the other provider has none");
    // A file that cannot be used: the pasted ID is tried and the reason comes along.
    put(Provider::Google, b"{ nope");
    let (app, problem) = app_for(Provider::Google, Some(drive.as_path()), &pasted);
    assert_eq!(app.unwrap().client_id, "pasted-google");
    assert!(problem.unwrap().contains("google.json"));
    // Nothing anywhere, and no drive at all.
    assert_eq!(app_for(Provider::Microsoft, None, &AppIds::default()), (None, None));
    assert_eq!(app_for(Provider::Google, None, &AppIds { google: Some(String::from("  ")), microsoft: None }).0, None);
}

#[test]
fn an_id_for_the_team_is_a_file_that_reads_back() {
    let dir = TempDir::new("migrate-app-file");
    let drive = dir.0.as_path();
    assert_eq!(read_app(drive, Provider::Google), Ok(None), "reading writes nothing");
    assert!(!drive.join(".azlin").exists(), "and makes no folder");
    let file = app_file(Provider::Google, " my-google-id ").unwrap();
    mirror_app(drive, Provider::Google, Some(&file)).unwrap();
    let kept = read_app(drive, Provider::Google).unwrap().unwrap();
    assert_eq!((kept.provider.as_str(), kept.client_id.as_str()), ("google", "my-google-id"));
    assert!(app_file(Provider::Google, "a b").is_err() && app_file(Provider::Google, "").is_err(), "an ID that is none");
    // A folder where the file belongs is no settings file.
    std::fs::create_dir_all(drive.join(Provider::Microsoft.file())).unwrap();
    assert!(read_app(drive, Provider::Microsoft).is_err());
}

#[test]
fn the_apps_of_several_drives_are_asked_in_turn_and_the_copy_follows_the_drive() {
    let dir = TempDir::new("migrate-app-among");
    let folders = [dir.0.join("one"), dir.0.join("two")];
    let pasted = AppIds { google: Some(String::from("pasted")), microsoft: None };
    let id = |provider| app_among(provider, &folders, &pasted).0.map(|app| app.client_id);
    assert_eq!(id(Provider::Google).as_deref(), Some("pasted"));
    let file = br#"{ "provider": "google", "client_id": "of-the-team" }"#;
    mirror_app(&folders[1], Provider::Google, Some(file)).unwrap();
    assert_eq!(id(Provider::Google).as_deref(), Some("of-the-team"), "the admin's comes first");
    // The admin's file is damaged: the pasted ID, and the reason.
    mirror_app(&folders[1], Provider::Google, Some(b"{ nope")).unwrap();
    let (app, why) = app_among(Provider::Google, &folders, &pasted);
    assert_eq!(app.map(|app| app.client_id).as_deref(), Some("pasted"));
    assert!(why.unwrap().contains("google.json"));
    // Taken out of the drive: gone here too, and a second time is no error.
    mirror_app(&folders[1], Provider::Google, None).unwrap();
    mirror_app(&folders[1], Provider::Google, None).unwrap();
    assert_eq!(app_among(Provider::Google, &folders, &AppIds::default()), (None, None));
}

#[test]
fn a_sign_in_without_its_app_id_gets_the_one_of_its_provider() {
    let grant = crate::oauth::Grant {
        access_token: String::from("a"),
        refresh_token: String::from("r"),
        expires_at: 1,
        token_url: String::from("https://oauth2.googleapis.com/token"),
        client_id: String::new(),
        client_secret: String::new(),
    };
    let pasted = AppIds { google: Some(String::from("my-id")), microsoft: None };
    let full = with_app_id(&grant, &[], &pasted).unwrap().unwrap();
    assert_eq!(full.client_id, "my-id");
    assert!(full.can_refresh());
    assert_eq!(with_app_id(&full, &[], &AppIds::default()), Ok(None), "it has one");
    let missing = with_app_id(&grant, &[], &AppIds::default()).unwrap_err();
    assert_eq!(missing, MissingApp { provider: Provider::Google, why: None });
    let unknown = crate::oauth::Grant { token_url: String::from("https://oauth.example/token"), ..grant.clone() };
    assert_eq!(with_app_id(&unknown, &[], &pasted), Ok(None), "no provider of ours");
    // A look-alike host gets no ID of ours.
    assert_eq!(provider_of("https://oauth2.googleapis.com.evil.example/token"), None);
    assert_eq!(provider_of("https://login.microsoftonline.com/common/oauth2/v2.0/token"), Some(Provider::Microsoft));
}

/// An ID for the whole team waits until a Send / Receive says what became of it. A colleague's other ID stays until the button
/// is pressed again, and an ID typed meanwhile is not lost with the answer for the one before.
#[test]
fn an_id_for_the_team_waits_for_its_answer_and_replaces_only_when_told() {
    let mut waiting = Vec::new();
    give(&mut waiting, "a1", Provider::Google, "one");
    give(&mut waiting, "a1", Provider::Microsoft, "ms");
    give(&mut waiting, "a2", Provider::Google, "one");
    assert!(waiting.len() == 3 && waiting.iter().all(ForTeam::goes), "each account and provider for itself");
    let asked = waiting[0].clone();
    answered(&mut waiting, &asked, &Shared::Other(String::from("theirs")));
    assert!(!waiting[0].goes(), "it does not go by itself");
    give(&mut waiting, "a1", Provider::Google, "one");
    assert!(waiting[0].goes() && waiting[0].replace);
    give(&mut waiting, "a1", Provider::Google, "two");
    answered(&mut waiting, &asked, &Shared::There);
    let ids: Vec<&str> = waiting.iter().map(|app| app.id.as_str()).collect();
    assert_eq!(ids, ["ms", "one", "two"], "the answer was for the ID before");
    let last = waiting[2].clone();
    assert!(!last.replace, "another ID asks anew");
    answered(&mut waiting, &last, &Shared::Failed(String::from("no")));
    assert_eq!(waiting.len(), 2);
    let file = app_file(Provider::Google, "one").unwrap();
    assert_eq!(app_id_in(&file, Provider::Google).as_deref(), Some("one"));
    assert_eq!(app_id_in(&file, Provider::Microsoft), None);
}

/// Where the others read the ID does not matter here: a drive in a bucket and the log of a team get the same bytes.
#[test]
fn an_id_goes_to_the_team_and_a_colleagues_other_one_stays_until_it_is_replaced() {
    let given = |id: &str, replace| ForTeam { account: String::from("a1"), provider: Provider::Google, id: id.to_string(), there: None, replace };
    let place = std::cell::RefCell::new(None::<Vec<u8>>);
    let put = |bytes: &[u8], keep: &dyn Fn(&[u8]) -> bool| {
        if place.borrow().as_deref().is_some_and(keep) {
            return Ok(SettingsPut::Kept);
        }
        place.replace(Some(bytes.to_vec()));
        Ok(SettingsPut::Written)
    };
    let there = || app_id_in(place.borrow().as_deref().unwrap(), Provider::Google).unwrap();
    assert_eq!(share(&given("one", false), put), Shared::There);
    assert_eq!(share(&given("one", false), put), Shared::There, "it is there already");
    assert_eq!(share(&given("two", false), put), Shared::Other(String::from("one")));
    assert_eq!(there(), "one");
    assert_eq!(share(&given("two", true), put), Shared::There);
    assert_eq!(there(), "two");
    assert_eq!(share(&given("two", false), |_, _| Err(String::from("no"))), Shared::Failed(String::from("no")));
    assert!(matches!(share(&given("no id", false), put), Shared::Failed(_)));
}

/// A storage that does not answer takes no app ID away.
#[test]
fn the_copy_of_the_teams_ids_stays_when_they_cannot_be_read() {
    let dir = crate::testutil::TempDir::new("team-app-ids");
    let file = |provider| Ok(Some(app_file(provider, "one").unwrap()));
    assert!(mirror_apps(&dir.0, file));
    let here = |provider| read_app(&dir.0, provider).unwrap().map(|app| app.client_id);
    assert_eq!(here(Provider::Microsoft).as_deref(), Some("one"));
    assert!(!mirror_apps(&dir.0, |_| Err(String::from("no answer"))));
    assert_eq!(here(Provider::Google).as_deref(), Some("one"));
    assert!(mirror_apps(&dir.0, |_| Ok(None)), "somebody has taken them back");
    assert_eq!(here(Provider::Google), None);
}

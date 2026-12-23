//! Moving, deleting and marking an IMAP account's mail, against a server in memory.

use std::collections::BTreeMap;

use super::*;
use crate::{
    folders::ServerMailbox,
    store::{index_from_jsonl, index_key},
    sync::{sync_account, MessageMeta, Selected, UidFlags},
    testutil::{MailFolder, TempDir},
};

/// 2026-09-30T08:42:00Z
const SEP_30: i64 = 1_790_757_720;

fn message(n: u32) -> Vec<u8> {
    format!(
        "Message-ID: <m{n}@example.org>\r\nDate: Wed, 30 Sep 2026 10:42:00 +0200\r\n\
         From: Ada <ada@example.org>\r\nTo: ben@example.org\r\nSubject: Message {n}\r\n\r\n\
         Body {n}\r\n"
    )
    .into_bytes()
}

#[derive(Default)]
struct Folder {
    attributes: Vec<String>,
    messages: BTreeMap<u32, Vec<u8>>,
    next: u32,
}

/// A server that keeps its mail in memory, takes moves and deletes, and says what it was asked.
#[derive(Default)]
struct Server {
    folders: BTreeMap<String, Folder>,
    open: String,
    uidvalidity: u32,
    /// Refuse every command that changes mail.
    refuse: bool,
    /// Refuse the commands that set or take off a flag, and no other.
    refuse_flags: bool,
    /// What was asked to change mail: `select_rw INBOX`, `move INBOX [2] Archive`, ...
    calls: Vec<String>,
}

impl Server {
    fn new() -> Server {
        Server {
            uidvalidity: 1,
            ..Server::default()
        }
    }

    fn with(mut self, name: &str, attributes: &[&str], uids: &[u32]) -> Server {
        self.folders.insert(
            name.to_string(),
            Folder {
                attributes: attributes.iter().map(|a| a.to_string()).collect(),
                messages: uids.iter().map(|&u| (u, message(u))).collect(),
                next: uids.iter().max().map_or(1, |u| u + 1),
            },
        );
        self
    }

    fn uids(&self, name: &str) -> Vec<u32> {
        self.folders[name].messages.keys().copied().collect()
    }

    fn selected(&self, name: &str) -> Result<Selected, SyncError> {
        let folder = self
            .folders
            .get(name)
            .ok_or_else(|| SyncError::Protocol(format!("no folder {name}")))?;
        Ok(Selected {
            uidvalidity: self.uidvalidity,
            uid_next: Some(folder.next),
            exists: folder.messages.len() as u32,
        })
    }

    fn changeable(&mut self, call: String) -> Result<(), SyncError> {
        self.calls.push(call);
        if self.refuse {
            return Err(SyncError::Protocol(String::from("NO [NOPERM] not allowed")));
        }
        Ok(())
    }
}

impl MailSource for Server {
    fn list(&mut self) -> Result<Vec<ServerMailbox>, SyncError> {
        Ok(self
            .folders
            .iter()
            .map(|(name, folder)| ServerMailbox {
                name: name.clone(),
                delimiter: Some(String::from("/")),
                attributes: folder.attributes.clone(),
            })
            .collect())
    }

    fn select(&mut self, name: &str) -> Result<Selected, SyncError> {
        self.open = name.to_string();
        self.selected(name)
    }

    fn select_rw(&mut self, name: &str) -> Result<Selected, SyncError> {
        self.calls.push(format!("select_rw {name}"));
        self.select(name)
    }

    fn search_from(&mut self, first: u32) -> Result<Vec<u32>, SyncError> {
        let uids = self.uids(&self.open.clone());
        let mut found: Vec<u32> = uids.iter().copied().filter(|&u| u >= first).collect();
        if let Some(&newest) = uids.last() {
            if !found.contains(&newest) {
                found.push(newest);
            }
        }
        Ok(found)
    }

    fn fetch_meta(&mut self, uids: &[u32]) -> Result<Vec<MessageMeta>, SyncError> {
        let folder = &self.folders[&self.open];
        Ok(uids
            .iter()
            .filter_map(|u| {
                folder.messages.get(u).map(|m| MessageMeta {
                    uid: *u,
                    size: Some(m.len() as u64),
                    flags: vec![String::from("\\Seen")],
                    internal_date: Some(SEP_30),
                })
            })
            .collect())
    }

    fn fetch_bodies(&mut self, uids: &[u32]) -> Result<Vec<(u32, Vec<u8>)>, SyncError> {
        let folder = &self.folders[&self.open];
        Ok(uids
            .iter()
            .filter_map(|u| folder.messages.get(u).map(|m| (*u, m.clone())))
            .collect())
    }

    fn all_flags(&mut self, _exists: u32) -> Result<Option<UidFlags>, SyncError> {
        let folder = &self.folders[&self.open];
        Ok(Some(
            folder
                .messages
                .keys()
                .map(|&u| (u, vec![String::from("\\Seen")]))
                .collect(),
        ))
    }

    fn store_flags(&mut self, uids: &[u32], flag: &str, on: bool) -> Result<(), SyncError> {
        self.changeable(format!("store {} {uids:?} {flag} {on}", self.open))?;
        if self.refuse_flags {
            return Err(SyncError::Protocol(String::from("NO [CANNOT] no new keywords")));
        }
        Ok(())
    }

    fn move_messages(&mut self, uids: &[u32], to: &str) -> Result<(), SyncError> {
        self.changeable(format!("move {} {uids:?} {to}", self.open))?;
        let from = self.open.clone();
        for uid in uids {
            let Some(bytes) = self.folders.get_mut(&from).and_then(|f| f.messages.remove(uid))
            else {
                continue;
            };
            let target = self.folders.get_mut(to).expect("the target folder");
            target.messages.insert(target.next, bytes);
            target.next += 1;
        }
        Ok(())
    }

    fn search_text(&mut self, words: &[&str]) -> Result<Option<Vec<u32>>, SyncError> {
        let folder = &self.folders[&self.open];
        Ok(Some(
            folder
                .messages
                .iter()
                .filter(|(_, bytes)| {
                    let text = String::from_utf8_lossy(bytes).to_lowercase();
                    words.iter().all(|word| text.contains(&word.to_lowercase()))
                })
                .map(|(uid, _)| *uid)
                .collect(),
        ))
    }

    fn create_folder(&mut self, server_name: &str) -> Result<(), SyncError> {
        self.changeable(format!("create {server_name}"))?;
        self.folders.insert(
            server_name.to_string(),
            Folder {
                next: 1,
                ..Folder::default()
            },
        );
        Ok(())
    }

    fn rename_folder(&mut self, from: &str, to: &str) -> Result<(), SyncError> {
        self.changeable(format!("rename {from} {to}"))?;
        let folder = self
            .folders
            .remove(from)
            .ok_or_else(|| SyncError::Protocol(format!("no folder {from}")))?;
        self.folders.insert(to.to_string(), folder);
        Ok(())
    }

    fn delete_folder(&mut self, server_name: &str) -> Result<(), SyncError> {
        self.changeable(format!("delete-folder {server_name}"))?;
        self.folders.remove(server_name);
        Ok(())
    }

    fn copy_messages(&mut self, uids: &[u32], to: &str) -> Result<(), SyncError> {
        self.changeable(format!("copy {} {uids:?} {to}", self.open))?;
        let copies: Vec<Vec<u8>> = uids
            .iter()
            .filter_map(|uid| self.folders[&self.open].messages.get(uid).cloned())
            .collect();
        let target = self.folders.get_mut(to).expect("the target folder");
        for bytes in copies {
            target.messages.insert(target.next, bytes);
            target.next += 1;
        }
        Ok(())
    }

    fn append(
        &mut self,
        server_name: &str,
        bytes: &[u8],
        flags: &[&str],
        _internal_date: Option<i64>,
    ) -> Result<(), SyncError> {
        self.changeable(format!("append {server_name} {flags:?}"))?;
        let folder = self
            .folders
            .get_mut(server_name)
            .ok_or_else(|| SyncError::Protocol(format!("no folder {server_name}")))?;
        folder.messages.insert(folder.next, bytes.to_vec());
        folder.next += 1;
        Ok(())
    }

    fn delete_messages(&mut self, uids: &[u32]) -> Result<(), SyncError> {
        self.changeable(format!("delete {} {uids:?}", self.open))?;
        let from = self.open.clone();
        for uid in uids {
            self.folders.get_mut(&from).unwrap().messages.remove(uid);
        }
        Ok(())
    }
}

/// An account synced once from `server`.
fn synced(name: &str, server: &mut Server) -> (TempDir, MailStore) {
    let dir = TempDir::new(name);
    let store = MailStore::new(dir.folder());
    let options = SyncOptions {
        now: SEP_30,
        ..SyncOptions::default()
    };
    sync_account(server, &store, &options, &mut |_| true).unwrap();
    (dir, store)
}

fn uids_here(store: &MailStore, folder: &str) -> Vec<u32> {
    match store.get(&index_key(folder)) {
        Ok(bytes) => index_from_jsonl(&String::from_utf8(bytes).unwrap())
            .iter()
            .map(|e| e.uid)
            .collect(),
        Err(_) => Vec::new(),
    }
}

fn mv(from: &str, uids: &[u32], to: &str) -> ImapAction {
    ImapAction::Move {
        from: from.to_string(),
        uids: uids.to_vec(),
        to: to.to_string(),
    }
}

fn delete(folder: &str, uids: &[u32]) -> ImapAction {
    ImapAction::Delete {
        folder: folder.to_string(),
        uids: uids.to_vec(),
    }
}

/// RED before: AzMail never wrote to an IMAP server; Archive, Junk and Move said "read-only".
#[test]
fn a_move_is_done_on_the_server_then_here_and_shows_in_the_target_folder() {
    let mut server = Server::new()
        .with("INBOX", &[], &[1, 2, 3])
        .with("Archive", &["\\Archive"], &[]);
    let (_dir, store) = synced("imap-move", &mut server);
    let moved = run(&mut server, &store, &mv("inbox", &[2], "archive"), SEP_30).unwrap();
    assert_eq!(moved, 1);
    assert_eq!(server.uids("INBOX"), vec![1, 3]);
    assert_eq!(server.uids("Archive"), vec![1]);
    assert_eq!(uids_here(&store, "inbox"), vec![1, 3]);
    assert_eq!(uids_here(&store, "archive"), vec![1]);
    assert_eq!(
        server.calls,
        vec![
            String::from("select_rw INBOX"),
            String::from("move INBOX [2] Archive")
        ]
    );
    // Nothing is held under removed/: the mail is on the server, in its new folder.
    assert!(store.keys(store::REMOVED_PREFIX).is_empty());
}

#[test]
fn a_move_the_server_refuses_changes_nothing_here() {
    let mut server = Server::new()
        .with("INBOX", &[], &[1, 2])
        .with("Archive", &["\\Archive"], &[]);
    let (_dir, store) = synced("imap-move-refused", &mut server);
    server.refuse = true;
    let refused = run(&mut server, &store, &mv("inbox", &[1], "archive"), SEP_30);
    assert!(
        matches!(&refused, Err(SyncError::Protocol(why)) if why.contains("NOPERM")),
        "{refused:?}"
    );
    assert_eq!(uids_here(&store, "inbox"), vec![1, 2]);
    assert_eq!(server.uids("INBOX"), vec![1, 2]);
}

#[test]
fn a_folder_the_server_renumbered_is_left_alone() {
    let mut server = Server::new()
        .with("INBOX", &[], &[1, 2])
        .with("Archive", &["\\Archive"], &[]);
    let (_dir, store) = synced("imap-move-renumbered", &mut server);
    server.uidvalidity = 2;
    let refused = run(&mut server, &store, &mv("inbox", &[1], "archive"), SEP_30);
    assert!(
        matches!(&refused, Err(SyncError::Protocol(why)) if why.contains("renumbered")),
        "{refused:?}"
    );
    assert_eq!(server.uids("INBOX"), vec![1, 2], "no message moved");
    assert_eq!(uids_here(&store, "inbox"), vec![1, 2]);
}

#[test]
fn delete_moves_to_the_trash_and_in_the_trash_it_is_for_good() {
    let mut server = Server::new()
        .with("INBOX", &[], &[1, 2])
        .with("Trash", &["\\Trash"], &[]);
    let (_dir, store) = synced("imap-delete", &mut server);
    assert_eq!(run(&mut server, &store, &delete("inbox", &[1]), SEP_30).unwrap(), 1);
    assert_eq!(server.uids("INBOX"), vec![2]);
    assert_eq!(server.uids("Trash"), vec![1]);
    assert_eq!(uids_here(&store, "inbox"), vec![2]);
    assert_eq!(uids_here(&store, "trash"), vec![1], "the Trash shows it at once");
    // In the Trash: for good.
    assert_eq!(run(&mut server, &store, &delete("trash", &[1]), SEP_30).unwrap(), 1);
    assert!(server.uids("Trash").is_empty());
    assert!(uids_here(&store, "trash").is_empty());
}

#[test]
fn delete_on_a_server_without_a_trash_says_so_and_deletes_nothing() {
    let mut server = Server::new().with("INBOX", &[], &[1]);
    let (_dir, store) = synced("imap-no-trash", &mut server);
    let refused = run(&mut server, &store, &delete("inbox", &[1]), SEP_30);
    // The refusal is a message of the resources, which the window says in its language.
    assert_eq!(refused, Err(SyncError::Refused(Phrase::new("azmail-refuse-no-trash"))));
    let _words = crate::l10n::in_english();
    let Err(SyncError::Refused(phrase)) = refused else { unreachable!("asserted above") };
    let said = azul_appkit::l10n::t_phrase(&phrase);
    assert!(said.contains("no Deleted Items folder"), "{said}");
    assert_eq!(server.uids("INBOX"), vec![1]);
    assert_eq!(uids_here(&store, "inbox"), vec![1]);
}

#[test]
fn mail_written_here_does_not_move_and_a_delete_takes_it_out_of_the_folder() {
    let mut server = Server::new()
        .with("INBOX", &[], &[1])
        .with("Sent", &["\\Sent"], &[])
        .with("Trash", &["\\Trash"], &[]);
    let (dir, store) = synced("imap-local-mail", &mut server);
    let copy = crate::send::file_message(&dir.folder(), "sent", &message(9), &[], SEP_30).unwrap();
    let local = copy.uid;
    let before = server.calls.len();
    let refused = run(&mut server, &store, &mv("sent", &[local], "trash"), SEP_30);
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(uids_here(&store, "sent"), vec![local]);
    assert_eq!(run(&mut server, &store, &delete("sent", &[local]), SEP_30).unwrap(), 1);
    assert!(uids_here(&store, "sent").is_empty());
    assert_eq!(store.size_of(&copy.path), None, "its file is gone too");
    assert_eq!(server.calls.len(), before, "the server was not asked to change anything");
}

#[test]
fn pushing_the_marks_sets_them_on_the_server_and_counts_them() {
    let mut server = Server::new().with("INBOX", &[], &[1, 2]);
    let (_dir, store) = synced("imap-push", &mut server);
    let mut marks = crate::listing::LocalFlags::create();
    marks.read.insert(1, false);
    store
        .put(&crate::listing::flags_key("inbox"), marks.to_json().as_bytes())
        .unwrap();
    let pushed = run(
        &mut server,
        &store,
        &ImapAction::PushMarks {
            folder: String::from("inbox"),
        },
        SEP_30,
    )
    .unwrap();
    assert_eq!(pushed, 1);
    assert!(server.calls.contains(&String::from("store INBOX [1] \\Seen false")));
}

fn keywords(folder: &str, uids: &[u32], add: &[&str], remove: &[&str]) -> ImapAction {
    ImapAction::SetKeywords {
        folder: folder.to_string(),
        uids: uids.to_vec(),
        add: add.iter().map(|k| k.to_string()).collect(),
        remove: remove.iter().map(|k| k.to_string()).collect(),
    }
}

fn judge(folder: &str, uids: &[u32], junk: bool, to: Option<&str>) -> ImapAction {
    ImapAction::Judge {
        folder: folder.to_string(),
        uids: uids.to_vec(),
        junk,
        to: to.map(str::to_string),
    }
}

/// The flags of the lines of `folder` here, by UID.
fn flags_here(store: &MailStore, folder: &str) -> BTreeMap<u32, Vec<String>> {
    match store.get(&index_key(folder)) {
        Ok(bytes) => index_from_jsonl(&String::from_utf8(bytes).unwrap())
            .into_iter()
            .map(|e| (e.uid, e.flags))
            .collect(),
        Err(_) => BTreeMap::new(),
    }
}

#[test]
fn keywords_are_set_and_taken_off_on_the_server_then_in_the_lines_here() {
    let mut server = Server::new().with("INBOX", &[], &[1, 2]);
    let (_dir, store) = synced("imap-keywords", &mut server);
    let first = keywords("inbox", &[2], &["azlin.cat.shop"], &[]);
    assert_eq!(run(&mut server, &store, &first, SEP_30).unwrap(), 1);
    let second = keywords("inbox", &[2], &["azlin.cat.news"], &["AZLIN.CAT.SHOP"]);
    assert_eq!(run(&mut server, &store, &second, SEP_30).unwrap(), 1);
    assert_eq!(
        server.calls,
        vec![
            String::from("select_rw INBOX"),
            String::from("store INBOX [2] azlin.cat.shop true"),
            String::from("select_rw INBOX"),
            String::from("store INBOX [2] AZLIN.CAT.SHOP false"),
            String::from("store INBOX [2] azlin.cat.news true"),
        ]
    );
    let flags = flags_here(&store, "inbox");
    assert_eq!(flags[&2], vec![String::from("\\Seen"), String::from("azlin.cat.news")]);
    assert_eq!(flags[&1], vec![String::from("\\Seen")], "the other message is as it was");
    // The same word twice is one word.
    run(&mut server, &store, &keywords("inbox", &[2], &["azlin.cat.news"], &[]), SEP_30).unwrap();
    assert_eq!(flags_here(&store, "inbox")[&2].len(), 2);
}

#[test]
fn a_keyword_the_server_refuses_changes_nothing_here() {
    let mut server = Server::new().with("INBOX", &[], &[1]);
    let (_dir, store) = synced("imap-keywords-refused", &mut server);
    server.refuse_flags = true;
    let refused = run(&mut server, &store, &keywords("inbox", &[1], &["$junk"], &[]), SEP_30);
    assert!(matches!(&refused, Err(SyncError::Protocol(why)) if why.contains("CANNOT")), "{refused:?}");
    assert_eq!(flags_here(&store, "inbox")[&1], vec![String::from("\\Seen")]);
}

#[test]
fn a_word_that_is_no_keyword_is_refused_before_the_server_is_asked() {
    for good in ["$junk", "$notjunk", "azlin.cat.updates", "a", "Work-2027_x"] {
        assert!(valid_keyword(good), "{good}");
    }
    let too_long = "k".repeat(MAX_KEYWORD + 1);
    for bad in ["", "two words", "a(b", "a)b", "a{b", "a]b", "a%b", "a*b", "a\"b", "\\Seen", "tab\there", "umlaut\u{e4}", &too_long] {
        assert!(!valid_keyword(bad), "{bad:?}");
    }
    assert!(valid_keyword(&"k".repeat(MAX_KEYWORD)));
    let mut server = Server::new().with("INBOX", &[], &[1]);
    let (_dir, store) = synced("imap-keywords-bad", &mut server);
    let refused = run(&mut server, &store, &keywords("inbox", &[1], &["two words"], &[]), SEP_30);
    assert!(matches!(&refused, Err(SyncError::Protocol(why)) if why.contains("is no keyword")), "{refused:?}");
    let many: Vec<String> = (0..=MAX_KEYWORDS).map(|n| format!("k{n}")).collect();
    let many = ImapAction::SetKeywords {
        folder: String::from("inbox"),
        uids: vec![1],
        add: many,
        remove: Vec::new(),
    };
    let refused = run(&mut server, &store, &many, SEP_30);
    assert!(matches!(&refused, Err(SyncError::Protocol(why)) if why.contains("at most")), "{refused:?}");
    assert!(server.calls.is_empty(), "the server was asked nothing: {:?}", server.calls);
}

#[test]
fn mail_written_here_gets_its_keyword_in_the_line_and_the_server_is_not_asked() {
    let mut server = Server::new().with("INBOX", &[], &[1]).with("Sent", &["\\Sent"], &[]);
    let (dir, store) = synced("imap-keywords-local", &mut server);
    let copy = crate::send::file_message(&dir.folder(), "sent", &message(9), &[], SEP_30).unwrap();
    let local = copy.uid;
    assert!(local >= LOCAL_UID_FLOOR);
    run(&mut server, &store, &keywords("sent", &[local], &["$notjunk"], &[]), SEP_30).unwrap();
    assert!(server.calls.is_empty(), "{:?}", server.calls);
    assert!(flags_here(&store, "sent")[&local].iter().any(|f| f == "$notjunk"));
}

#[test]
fn a_judgement_sets_the_word_for_the_new_folder_takes_off_the_other_and_moves() {
    let mut server = Server::new().with("INBOX", &[], &[1, 2]).with("Junk", &["\\Junk"], &[]);
    let (_dir, store) = synced("imap-judge-move", &mut server);
    run(&mut server, &store, &keywords("inbox", &[1], &["$notjunk"], &[]), SEP_30).unwrap();
    server.calls.clear();
    let moved = run(&mut server, &store, &judge("inbox", &[1], true, Some("spam")), SEP_30).unwrap();
    assert_eq!(moved, 1);
    assert_eq!(
        server.calls,
        vec![
            String::from("select_rw INBOX"),
            String::from("store INBOX [1] $notjunk false"),
            String::from("store INBOX [1] $junk true"),
            String::from("select_rw INBOX"),
            String::from("move INBOX [1] Junk"),
        ]
    );
    assert_eq!(server.uids("INBOX"), vec![2]);
    assert_eq!(uids_here(&store, "spam"), vec![1]);
    assert_eq!(uids_here(&store, "inbox"), vec![2]);
}

#[test]
fn a_server_that_takes_no_keyword_does_not_stop_the_move() {
    let mut server = Server::new().with("INBOX", &[], &[1]).with("Junk", &["\\Junk"], &[]);
    let (_dir, store) = synced("imap-judge-nokeyword", &mut server);
    server.refuse_flags = true;
    let moved = run(&mut server, &store, &judge("inbox", &[1], true, Some("spam")), SEP_30).unwrap();
    assert_eq!(moved, 1);
    assert_eq!(server.uids("Junk"), vec![1]);
    // Without a move the refusal is the answer: nothing else was asked.
    let mut server = Server::new().with("INBOX", &[], &[1]);
    let (_dir, store) = synced("imap-judge-nokeyword-keep", &mut server);
    server.refuse_flags = true;
    let kept = run(&mut server, &store, &judge("inbox", &[1], false, None), SEP_30);
    assert!(matches!(&kept, Err(SyncError::Protocol(why)) if why.contains("CANNOT")), "{kept:?}");
}

#[test]
fn a_judgement_without_a_move_marks_the_message_where_it_is() {
    let mut server = Server::new().with("INBOX", &[], &[1, 2]);
    let (_dir, store) = synced("imap-judge-keep", &mut server);
    assert_eq!(run(&mut server, &store, &judge("inbox", &[2], false, None), SEP_30).unwrap(), 1);
    assert_eq!(server.uids("INBOX"), vec![1, 2]);
    assert_eq!(
        server.calls,
        vec![
            String::from("select_rw INBOX"),
            String::from("store INBOX [2] $junk false"),
            String::from("store INBOX [2] $notjunk true"),
        ]
    );
    assert!(flags_here(&store, "inbox")[&2].iter().any(|f| f == "$notjunk"));
    assert!(!flags_here(&store, "inbox")[&1].iter().any(|f| f == "$notjunk"));
}

#[test]
fn the_actions_read_as_a_line_in_a_script() {
    assert_eq!(keywords("inbox", &[1], &["a", "b"], &["c"]).describe(), "keywords inbox +a,b -c");
    assert_eq!(judge("inbox", &[1], true, Some("spam")).describe(), "judge inbox $junk spam");
    assert_eq!(judge("spam", &[1], false, None).describe(), "judge spam $notjunk");
}

#[test]
fn an_action_names_a_folder_the_server_does_not_have() {
    let mut server = Server::new().with("INBOX", &[], &[1]);
    let (_dir, store) = synced("imap-unknown-folder", &mut server);
    let refused = run(&mut server, &store, &mv("inbox", &[1], "Work"), SEP_30);
    assert!(
        matches!(&refused, Err(SyncError::Protocol(why)) if why.contains("no folder Work")),
        "{refused:?}"
    );
}

/// RED before: a mail sent from an IMAP account stayed a local copy in the Sent folder here; the
/// server's Sent folder (and so every other program of the user) never saw it.
#[test]
fn a_sent_copy_is_filed_on_the_server_and_leaves_the_folder_here() {
    let mut server = Server::new()
        .with("INBOX", &[], &[1])
        .with("Sent", &["\\Sent"], &[]);
    let (dir, store) = synced("imap-sent-copy", &mut server);
    let copy = crate::send::file_message(&dir.folder(), "sent", &message(9), &[String::from("\\Seen")], SEP_30)
        .unwrap();
    assert!(copy.uid >= LOCAL_UID_FLOOR);
    assert_eq!(upload_sent_copies(&mut server, &store).unwrap(), 1);
    assert_eq!(server.uids("Sent"), vec![1]);
    assert!(server.calls.contains(&String::from("append Sent [\"\\\\Seen\"]")), "{:?}", server.calls);
    assert!(uids_here(&store, "sent").is_empty(), "the local copy went at once");
    // Nothing is filed twice.
    assert_eq!(upload_sent_copies(&mut server, &store).unwrap(), 0);
    // The next sync brings the server's copy.
    let options = SyncOptions {
        now: SEP_30,
        ..SyncOptions::default()
    };
    sync_account(&mut server, &store, &options, &mut |_| true).unwrap();
    assert_eq!(uids_here(&store, "sent"), vec![1]);
}

#[test]
fn a_server_without_a_sent_folder_keeps_the_copy_here() {
    let mut server = Server::new().with("INBOX", &[], &[1]);
    let (dir, store) = synced("imap-sent-none", &mut server);
    let copy = crate::send::file_message(&dir.folder(), "sent", &message(9), &[], SEP_30).unwrap();
    assert_eq!(upload_sent_copies(&mut server, &store).unwrap(), 0);
    assert_eq!(uids_here(&store, "sent"), vec![copy.uid]);
}

#[test]
fn a_server_that_refuses_the_copy_keeps_it_for_the_next_send_receive() {
    let mut server = Server::new()
        .with("INBOX", &[], &[1])
        .with("Sent", &["\\Sent"], &[]);
    let (dir, store) = synced("imap-sent-refused", &mut server);
    let copy = crate::send::file_message(&dir.folder(), "sent", &message(9), &[], SEP_30).unwrap();
    server.refuse = true;
    assert!(upload_sent_copies(&mut server, &store).is_err());
    assert_eq!(uids_here(&store, "sent"), vec![copy.uid]);
}

/// A provider that files the copy itself (Gmail, Outlook) brings it with the next sync: the
/// local copy has the same Message-ID and goes.
#[test]
fn a_local_copy_the_server_has_as_well_is_taken_out_of_the_folder() {
    let mut server = Server::new()
        .with("INBOX", &[], &[1])
        .with("Sent", &["\\Sent"], &[]);
    let (dir, store) = synced("imap-twins", &mut server);
    let copy = crate::send::file_message(&dir.folder(), "sent", &message(9), &[], SEP_30).unwrap();
    // The provider filed its own copy of the same message.
    server
        .folders
        .get_mut("Sent")
        .unwrap()
        .messages
        .insert(1, message(9));
    server.folders.get_mut("Sent").unwrap().next = 2;
    let options = SyncOptions {
        now: SEP_30,
        ..SyncOptions::default()
    };
    sync_account(&mut server, &store, &options, &mut |_| true).unwrap();
    assert_eq!(uids_here(&store, "sent"), vec![1, copy.uid], "both are here before the twin goes");
    assert_eq!(drop_twins(&store, "sent").unwrap(), 1);
    assert_eq!(uids_here(&store, "sent"), vec![1]);
    // Mail with another Message-ID stays.
    let other = crate::send::file_message(&dir.folder(), "sent", &message(10), &[], SEP_30).unwrap();
    assert_eq!(drop_twins(&store, "sent").unwrap(), 0);
    assert!(uids_here(&store, "sent").contains(&other.uid));
}

/// A panic in the thread of a command is a plain answer, not silence: the window's clock would wait for
/// the silence.
#[test]
fn a_panic_in_a_command_is_a_plain_answer() {
    assert_eq!(guarded(|| Ok(3)), Ok(3));
    assert_eq!(guarded(|| Err(String::from("no"))), Err(String::from("no")));
    let stopped = guarded(|| -> Result<u64, String> { panic!("a bug in a test") });
    let why = stopped.unwrap_err();
    assert!(why.contains("canceled this command unexpectedly"), "{why}");
    assert!(!why.contains("a bug in a test"), "the detail goes to the log, not to the window");
    // The window's command answers with a message of the resources, which the window says in its language.
    let canceled = guarded_action(|| -> Result<u64, SyncError> { panic!("a bug in a test") });
    assert_eq!(canceled, Err(SyncError::Refused(Phrase::new("azmail-command-canceled"))));
    assert_eq!(guarded_action(|| Ok(3)), Ok(3));
}

fn folder_exists_here(store: &MailStore, key: &str) -> bool {
    store.size_of(&index_key(key)).is_some()
}

/// RED before: the Folder tab's New Folder, Rename and Delete Folder were greyed out; folders could be made
/// only on the server by another program.
#[test]
fn a_new_folder_is_made_on_the_server_and_shows_here() {
    let mut server = Server::new().with("INBOX", &[], &[1]);
    let (_dir, store) = synced("imap-new-folder", &mut server);
    let made = ImapAction::CreateFolder {
        name: String::from("Work/Büro"),
    };
    assert_eq!(run(&mut server, &store, &made, SEP_30).unwrap(), 1);
    assert!(server.folders.contains_key("Work/B&APw-ro"), "{:?}", server.folders.keys());
    assert!(folder_exists_here(&store, "Work.Büro"));
}

#[test]
fn a_folder_name_the_server_could_not_take_is_refused_before_it_is_asked() {
    let mut server = Server::new().with("INBOX", &[], &[1]);
    let (_dir, store) = synced("imap-bad-folder-name", &mut server);
    let before = server.calls.len();
    let long = "x".repeat(201);
    for name in ["", " / ", "a*b", "50%", "line\nbreak", long.as_str()] {
        let refused = run(&mut server, &store, &ImapAction::CreateFolder { name: name.to_string() }, SEP_30);
        assert!(matches!(refused, Err(SyncError::Refused(_))), "{name:?}: {refused:?}");
    }
    assert_eq!(server.calls.len(), before, "the server was not asked");
    assert_eq!(server_folder_name("Büro/Akten", ".").unwrap(), "B&APw-ro.Akten");
}

#[test]
fn a_renamed_folder_takes_its_messages_and_marks_to_the_new_name() {
    let mut server = Server::new().with("INBOX", &[], &[1]).with("Work", &[], &[1, 2]);
    let (_dir, store) = synced("imap-rename-folder", &mut server);
    let mut marks = crate::listing::LocalFlags::create();
    marks.flagged.insert(2, true);
    store
        .put(&crate::listing::flags_key("Work"), marks.to_json().as_bytes())
        .unwrap();
    let rename = ImapAction::RenameFolder {
        folder: String::from("Work"),
        name: String::from("Büro"),
    };
    assert_eq!(run(&mut server, &store, &rename, SEP_30).unwrap(), 1);
    assert!(server.folders.contains_key("B&APw-ro") && !server.folders.contains_key("Work"));
    assert_eq!(uids_here(&store, "Büro"), vec![1, 2]);
    assert!(!folder_exists_here(&store, "Work"), "the old name is gone here");
    assert!(store.get(&crate::listing::flags_key("Büro")).is_ok(), "the marks went along");
    // The Inbox and the other folders that have a task keep their names.
    let inbox = ImapAction::RenameFolder {
        folder: String::from("inbox"),
        name: String::from("Post"),
    };
    assert!(run(&mut server, &store, &inbox, SEP_30).is_err());
}

#[test]
fn a_deleted_folder_is_held_here_and_a_folder_with_a_task_cannot_be_deleted() {
    let mut server = Server::new()
        .with("INBOX", &[], &[1])
        .with("Work", &[], &[1, 2])
        .with("Trash", &["\\Trash"], &[]);
    let (_dir, store) = synced("imap-delete-folder", &mut server);
    let gone = ImapAction::DeleteFolder {
        folder: String::from("Work"),
    };
    assert_eq!(run(&mut server, &store, &gone, SEP_30).unwrap(), 1);
    assert!(!server.folders.contains_key("Work"));
    assert!(!folder_exists_here(&store, "Work"));
    let held = store.keys(store::REMOVED_PREFIX);
    assert!(held.iter().any(|key| key.ends_with("/2.eml")), "held, not deleted: {held:?}");
    for key in ["inbox", "trash"] {
        let refused = run(&mut server, &store, &ImapAction::DeleteFolder { folder: key.to_string() }, SEP_30);
        assert!(refused.is_err(), "{key}");
    }
    assert!(server.folders.contains_key("INBOX") && server.folders.contains_key("Trash"));
    // A server that refuses the delete leaves the copy here where it is.
    let mut server = Server::new().with("INBOX", &[], &[1]).with("Work", &[], &[1]);
    let (_dir, store) = synced("imap-delete-folder-refused", &mut server);
    server.refuse = true;
    assert!(run(&mut server, &store, &gone, SEP_30).is_err());
    assert!(folder_exists_here(&store, "Work") && store.keys(store::REMOVED_PREFIX).is_empty());
}

#[test]
fn a_copy_stays_where_it_was_and_shows_in_the_target() {
    let mut server = Server::new().with("INBOX", &[], &[1, 2]).with("Work", &[], &[]);
    let (_dir, store) = synced("imap-copy-to", &mut server);
    let copy = ImapAction::CopyTo {
        from: String::from("inbox"),
        uids: vec![2],
        to: String::from("Work"),
    };
    assert_eq!(run(&mut server, &store, &copy, SEP_30).unwrap(), 1);
    assert_eq!(server.uids("INBOX"), vec![1, 2]);
    assert_eq!(server.uids("Work"), vec![1]);
    assert_eq!(uids_here(&store, "inbox"), vec![1, 2]);
    assert_eq!(uids_here(&store, "Work"), vec![1]);
}

/// The part of a search the files here cannot answer: the older mail the first Send/Receive left on the server.
#[test]
fn a_search_asks_the_server_for_the_mail_below_the_floor_only() {
    let mut server = Server::new().with("INBOX", &[], &[1, 2, 3, 4]);
    let (_dir, store) = synced("imap-search-server", &mut server);
    // A whole folder is searched here, not on the server.
    assert!(server_search(&mut server, &store, "inbox", "message").unwrap().is_empty());
    // A folder with older mail on the server: UIDs 1 and 2 are not downloaded.
    let mut state = FolderState::from_json(&String::from_utf8(store.get(&store::state_key("inbox")).unwrap()).unwrap()).unwrap();
    state.floor_uid = 3;
    state.not_downloaded = 2;
    store.put(&store::state_key("inbox"), state.to_json().as_bytes()).unwrap();
    assert_eq!(server_search(&mut server, &store, "inbox", "message").unwrap(), vec![1, 2]);
    assert_eq!(server_search(&mut server, &store, "inbox", "message m2@example").unwrap(), vec![2], "every word, in the header or the text");
    assert!(server_search(&mut server, &store, "inbox", "elephant").unwrap().is_empty());
    assert!(server_search(&mut server, &store, "inbox", "   ").unwrap().is_empty());
    assert!(server_search(&mut server, &store, "nothing", "message").unwrap().is_empty());
}

/// RED before: a draft saved in an IMAP account stayed on this computer; the server's Drafts folder (and a phone
/// or a webmail of the same user) never had it.
#[test]
fn a_draft_saved_here_is_filed_on_the_server_with_its_flag_and_leaves_the_folder_here() {
    let mut server = Server::new()
        .with("INBOX", &[], &[1])
        .with("Drafts", &["\\Drafts"], &[]);
    let (dir, store) = synced("imap-draft-upload", &mut server);
    let flags = [String::from("\\Seen"), String::from("\\Draft")];
    let draft = crate::send::file_message(&dir.folder(), "drafts", &message(9), &flags, SEP_30).unwrap();
    assert!(draft.uid >= LOCAL_UID_FLOOR);
    assert_eq!(upload_local_drafts(&mut server, &store).unwrap(), 1);
    assert_eq!(server.uids("Drafts"), vec![1]);
    assert!(server.calls.contains(&String::from("append Drafts [\"\\\\Draft\", \"\\\\Seen\"]")), "{:?}", server.calls);
    assert!(uids_here(&store, "drafts").is_empty());
    assert_eq!(upload_local_drafts(&mut server, &store).unwrap(), 0, "nothing is filed twice");
}

#[test]
fn a_draft_the_server_has_that_was_replaced_is_deleted_there_once_and_the_note_clears() {
    let mut server = Server::new()
        .with("INBOX", &[], &[1])
        .with("Drafts", &["\\Drafts"], &[1, 2, 3]);
    let (_dir, store) = synced("imap-draft-delete", &mut server);
    note_server_delete(&store, 2).unwrap();
    note_server_delete(&store, 2).unwrap();
    note_server_delete(&store, 3).unwrap();
    assert_eq!(apply_draft_deletes(&mut server, &store).unwrap(), 2, "one note per draft, however often it was made");
    assert_eq!(server.uids("Drafts"), vec![1]);
    let calls = server.calls.len();
    assert_eq!(apply_draft_deletes(&mut server, &store).unwrap(), 0);
    assert_eq!(server.calls.len(), calls, "the note is cleared: the server is not asked again");
}

/// RED before: Send pressed after a Send/Receive had filed the draft and before it fetched it left the server's
/// copy as a draft, for nothing here named it.
#[test]
fn a_draft_sent_between_its_filing_and_its_fetch_goes_once_it_is_here() {
    let mut server = Server::new()
        .with("INBOX", &[], &[1])
        .with("Drafts", &["\\Drafts"], &[1, 2]);
    let (_dir, store) = synced("imap-draft-filed", &mut server);
    let id = sync::read_index(&store, "drafts").unwrap()[&2].message_id.clone();
    assert!(!id.is_empty());
    note_filed_draft(&store, &id).unwrap();
    note_filed_draft(&store, "not-fetched-yet@example.org").unwrap();
    assert_eq!(apply_draft_deletes(&mut server, &store).unwrap(), 1);
    assert_eq!(server.uids("Drafts"), vec![1]);
    assert_eq!(read_draft_deletes(&store).unwrap().message_ids, ["not-fetched-yet@example.org"], "it waits on");
    assert_eq!(apply_draft_deletes(&mut server, &store).unwrap(), 0);
}

#[test]
fn a_draft_sent_while_it_is_being_filed_leaves_its_message_id_to_look_for() {
    let mut server = Server::new().with("INBOX", &[], &[1]).with("Drafts", &["\\Drafts"], &[]);
    let (dir, store) = synced("imap-draft-midway", &mut server);
    let file = |n: u32| crate::send::file_message(&dir.folder(), "drafts", &message(n), &[], SEP_30).unwrap();
    let here = file(8);
    let_go_of_filed(&store, Role::Drafts, "drafts", &here).unwrap();
    assert!(uids_here(&store, "drafts").is_empty(), "filed on the server: gone here");
    assert!(read_draft_deletes(&store).unwrap().message_ids.is_empty());
    // This one was sent between the reading of the folder and the server's answer.
    let sent = file(9);
    drop_local(&store, "drafts", &[sent.uid]).unwrap();
    let_go_of_filed(&store, Role::Drafts, "drafts", &sent).unwrap();
    assert_eq!(read_draft_deletes(&store).unwrap().message_ids, [sent.message_id]);
}

/// RED before: the number was free for the next draft, and the answer to the first one's upload deleted that one,
/// which no server had.
#[test]
fn a_new_draft_with_the_number_of_the_filed_one_stays() {
    let mut server = Server::new().with("INBOX", &[], &[1]).with("Drafts", &["\\Drafts"], &[]);
    let (dir, store) = synced("imap-draft-reused", &mut server);
    let file = |n: u32| crate::send::file_message(&dir.folder(), "drafts", &message(n), &[], SEP_30).unwrap();
    let first = file(8);
    drop_local(&store, "drafts", &[first.uid]).unwrap();
    let second = file(9);
    assert_eq!(second.uid, first.uid, "the premise");
    let_go_of_filed(&store, Role::Drafts, "drafts", &first).unwrap();
    assert_eq!(sync::read_index(&store, "drafts").unwrap()[&second.uid].message_id, second.message_id);
    assert_eq!(read_draft_deletes(&store).unwrap().message_ids, [first.message_id]);
}

#[test]
fn what_is_noted_while_the_server_deletes_stays_noted() {
    let mut server = Server::new().with("INBOX", &[], &[1]).with("Drafts", &["\\Drafts"], &[1, 2, 3]);
    let (_dir, store) = synced("imap-draft-noted-late", &mut server);
    note_server_delete(&store, 2).unwrap();
    let asked = read_draft_deletes(&store).unwrap();
    note_server_delete(&store, 3).unwrap();
    note_filed_draft(&store, "late@example.org").unwrap();
    clear_deleted(&store, &asked).unwrap();
    let left = read_draft_deletes(&store).unwrap();
    assert_eq!((left.uids.as_slice(), left.message_ids.len()), (&[3][..], 1));
    assert_eq!(left.uidvalidity, asked.uidvalidity, "3 is still a number of that folder");
}

#[test]
fn a_renumbered_drafts_folder_or_a_server_without_one_deletes_nothing() {
    let mut server = Server::new().with("INBOX", &[], &[1]).with("Drafts", &["\\Drafts"], &[1, 2]);
    let (_dir, store) = synced("imap-draft-delete-renumbered", &mut server);
    note_server_delete(&store, 2).unwrap();
    server.uidvalidity = 7;
    assert_eq!(apply_draft_deletes(&mut server, &store).unwrap(), 0);
    assert_eq!(server.uids("Drafts"), vec![1, 2], "the UIDs name other messages now: nothing is deleted");
    // A server with no Drafts folder: the note waits.
    let mut bare = Server::new().with("INBOX", &[], &[1]);
    let (_dir2, store2) = synced("imap-draft-delete-bare", &mut bare);
    note_server_delete(&store2, 5).unwrap();
    assert_eq!(apply_draft_deletes(&mut bare, &store2).unwrap(), 0);
    bare = bare.with("Drafts", &["\\Drafts"], &[5]);
    assert_eq!(apply_draft_deletes(&mut bare, &store2).unwrap(), 1);
}

/// RED before: the refusal of the server was written on the console of a program that has none, and the window said "All folders are up to
/// date" while the draft was on this computer alone.
#[test]
fn a_draft_the_server_does_not_take_is_in_the_report_of_every_pass_until_it_does() {
    let mut server = Server::new()
        .with("INBOX", &[], &[1])
        .with("Drafts", &["\\Drafts"], &[]);
    let (dir, store) = synced("imap-draft-refused", &mut server);
    let flags = [String::from("\\Seen"), String::from("\\Draft")];
    crate::send::file_message(&dir.folder(), "drafts", &message(9), &flags, SEP_30).unwrap();
    let account = crate::sample::sample_account();
    let options = SyncOptions { now: SEP_30, ..SyncOptions::default() };
    let rules = Ok(crate::rules::RuleSet::default());
    let mut pass = |server: &mut Server| crate::sources::sync(server, &account, &store, &options, &rules, &mut |_| true).expect("the folders came");
    server.refuse = true;
    for _ in 0..2 {
        let report = pass(&mut server);
        assert!(matches!(report.problems.as_slice(), [crate::sync::Problem::DraftsNotFiled(SyncError::Protocol(why))] if why.contains("NOPERM")), "{:?}", report.problems);
    }
    server.refuse = false;
    assert!(pass(&mut server).problems.is_empty());
    assert_eq!(server.uids("Drafts"), vec![1]);
}

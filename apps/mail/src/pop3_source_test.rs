//! A POP3 account's sync, against a POP3 server in memory that keeps the messages it is told to keep and carries
//! out its deletions when a session ends with QUIT, as a real one does.

use std::{
    cell::RefCell,
    collections::{BTreeSet, VecDeque},
    io::{Read, Write},
    rc::Rc,
};

use super::*;
use crate::{
    store::{index_key, index_to_jsonl},
    sync::{read_index, sync_account, SyncOptions},
    testutil::{MailFolder, TempDir},
};

/// 2026-09-30T08:42:00Z
const SEP_30: i64 = 1_790_757_720;

fn message(n: u32) -> Vec<u8> {
    format!(
        "Message-ID: <m{n}@example.org>\r\nDate: Wed, 30 Sep 2026 10:42:00 +0200\r\n\
         From: Ada <ada@example.org>\r\nTo: ben@example.org\r\nSubject: Message {n}\r\n\r\n\
         Body {n}\r\n.Starts with a dot\r\n"
    )
    .into_bytes()
}

/// The server's mailbox and what it was asked, shared between the server and the test.
#[derive(Default)]
struct Maildrop {
    /// (unique id, message) in the order of the maildrop.
    messages: Vec<(String, Vec<u8>)>,
    marked: BTreeSet<usize>,
    /// The commands the client sent, one each.
    log: Vec<String>,
    /// Sessions that ended with QUIT.
    quits: u32,
    /// The connection breaks when this message number is asked for.
    break_at_retr: Option<usize>,
    /// The server says no when this message number is asked for.
    refuse_retr: Option<usize>,
    uidl: bool,
}

impl Maildrop {
    fn with(ids: &[u32]) -> Rc<RefCell<Maildrop>> {
        Rc::new(RefCell::new(Maildrop {
            messages: ids.iter().map(|n| (format!("id-{n}"), message(*n))).collect(),
            uidl: true,
            ..Maildrop::default()
        }))
    }
}

/// One session: what the client wrote, and the answers waiting to be read.
struct Session {
    drop: Rc<RefCell<Maildrop>>,
    pending: Vec<u8>,
    out: VecDeque<u8>,
    closed: bool,
}

fn session(drop: &Rc<RefCell<Maildrop>>) -> Session {
    drop.borrow_mut().marked.clear();
    Session {
        drop: drop.clone(),
        pending: Vec::new(),
        out: VecDeque::new(),
        closed: false,
    }
}

impl Session {
    fn say(&mut self, text: &str) {
        self.out.extend(text.as_bytes());
    }

    fn command(&mut self, line: &str) {
        let mut state = self.drop.borrow_mut();
        state.log.push(line.to_string());
        let mut words = line.split_whitespace();
        let verb = words.next().unwrap_or_default().to_ascii_uppercase();
        let number: Option<usize> = words.next().and_then(|w| w.parse().ok());
        let live: Vec<(usize, &(String, Vec<u8>))> = state
            .messages
            .iter()
            .enumerate()
            .filter(|(i, _)| !state.marked.contains(&(i + 1)))
            .map(|(i, m)| (i + 1, m))
            .collect();
        let mut reply = String::new();
        match verb.as_str() {
            "USER" | "PASS" | "NOOP" => reply.push_str("+OK\r\n"),
            "CAPA" => {
                reply.push_str("+OK\r\nTOP\r\nUSER\r\n");
                if state.uidl {
                    reply.push_str("UIDL\r\n");
                }
                reply.push_str(".\r\n");
            }
            "STAT" => {
                let bytes: usize = live.iter().map(|(_, m)| m.1.len()).sum();
                reply.push_str(&format!("+OK {} {bytes}\r\n", live.len()));
            }
            "LIST" => {
                reply.push_str("+OK\r\n");
                for (n, m) in &live {
                    reply.push_str(&format!("{n} {}\r\n", m.1.len()));
                }
                reply.push_str(".\r\n");
            }
            "UIDL" if state.uidl => {
                reply.push_str("+OK\r\n");
                for (n, m) in &live {
                    reply.push_str(&format!("{n} {}\r\n", m.0));
                }
                reply.push_str(".\r\n");
            }
            "UIDL" => reply.push_str("-ERR unknown command\r\n"),
            "RETR" | "TOP" => {
                let found = number.and_then(|n| live.iter().find(|(i, _)| *i == n).map(|(_, m)| m.1.clone()));
                if verb == "RETR" && number.is_some() && number == state.break_at_retr {
                    self.closed = true;
                    return;
                }
                match found {
                    _ if verb == "RETR" && number.is_some() && number == state.refuse_retr => reply.push_str("-ERR [SYS/TEMP] try again\r\n"),
                    None => reply.push_str("-ERR no such message\r\n"),
                    Some(bytes) => {
                        let text = String::from_utf8_lossy(&bytes).into_owned();
                        let shown = if verb == "TOP" {
                            text.split("\r\n\r\n").next().unwrap_or_default().to_string() + "\r\n\r\n"
                        } else {
                            text
                        };
                        reply.push_str("+OK\r\n");
                        for line in shown.split_inclusive("\r\n") {
                            if line.starts_with('.') {
                                reply.push('.');
                            }
                            reply.push_str(line);
                        }
                        reply.push_str(".\r\n");
                    }
                }
            }
            "DELE" => match number.filter(|n| live.iter().any(|(i, _)| i == n)) {
                Some(n) => {
                    drop(live);
                    state.marked.insert(n);
                    reply.push_str("+OK marked\r\n");
                }
                None => reply.push_str("-ERR no such message\r\n"),
            },
            "QUIT" => {
                let marked = state.marked.clone();
                drop(live);
                let kept: Vec<(String, Vec<u8>)> = state
                    .messages
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !marked.contains(&(i + 1)))
                    .map(|(_, m)| m.clone())
                    .collect();
                state.messages = kept;
                state.quits += 1;
                reply.push_str("+OK bye\r\n");
            }
            _ => reply.push_str("-ERR unknown command\r\n"),
        }
        drop(state);
        self.say(&reply);
    }
}

impl Read for Session {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut n = 0;
        while n < buf.len() {
            match self.out.pop_front() {
                Some(b) => {
                    buf[n] = b;
                    n += 1;
                }
                None => break,
            }
        }
        // No bytes left: the connection ended (an empty read), or broke.
        Ok(n)
    }
}

impl Write for Session {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.pending.extend_from_slice(buf);
        while let Some(end) = self.pending.windows(2).position(|w| w == b"\r\n") {
            let line: Vec<u8> = self.pending.drain(..end + 2).collect();
            let text = String::from_utf8_lossy(&line[..end]).into_owned();
            if !self.closed {
                self.command(&text);
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn options() -> SyncOptions {
    SyncOptions {
        now: SEP_30,
        ..SyncOptions::default()
    }
}

fn caps_of(drop: &Rc<RefCell<Maildrop>>) -> Capabilities {
    let mut caps = Capabilities {
        top: true,
        user: true,
        ..Capabilities::default()
    };
    caps.uidl = drop.borrow().uidl;
    caps
}

fn source(
    drop: &Rc<RefCell<Maildrop>>,
    store: &MailStore,
    delete_after: bool,
) -> Result<Pop3Source<Session>, SyncError> {
    // The greeting and the sign-in are the server's first words: the fake starts after them.
    let pop = Pop3::new(session(drop));
    Pop3Source::from_session(pop, caps_of(drop), store.clone(), delete_after, SEP_30)
}

fn commands(drop: &Rc<RefCell<Maildrop>>, verb: &str) -> usize {
    drop.borrow().log.iter().filter(|c| c.starts_with(verb)).count()
}

#[test]
fn the_inbox_is_downloaded_once_and_a_new_message_alone_the_next_time() {
    let dir = TempDir::new("pop3-once");
    let store = MailStore::new(dir.folder());
    let server = Maildrop::with(&[1, 2, 3]);

    let mut first = source(&server, &store, false).unwrap();
    let report = sync_account(&mut first, &store, &options(), &mut |_| true).unwrap();
    first.close();
    assert_eq!(report.folders.len(), 1);
    assert_eq!(report.folders[0].fetched, 3);
    let index = read_index(&store, "inbox").unwrap();
    assert_eq!(index.keys().copied().collect::<Vec<_>>(), vec![1, 2, 3]);
    assert_eq!(index[&1].subject, "Message 1");
    // The message keeps a line that starts with a dot, as the server stuffed and the client unstuffed it.
    let bytes = store.get(&index[&1].path).unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("\r\n.Starts with a dot\r\n"));
    assert_eq!(server.borrow().messages.len(), 3, "nothing is deleted on the server");

    // The next session: nothing is asked for again.
    let retrs = commands(&server, "RETR");
    let mut second = source(&server, &store, false).unwrap();
    let report = sync_account(&mut second, &store, &options(), &mut |_| true).unwrap();
    second.close();
    assert_eq!(report.folders[0].fetched, 0);
    assert_eq!(commands(&server, "RETR"), retrs);

    // A new message comes with the next UID.
    server.borrow_mut().messages.push((String::from("id-4"), message(4)));
    let mut third = source(&server, &store, false).unwrap();
    let report = sync_account(&mut third, &store, &options(), &mut |_| true).unwrap();
    third.close();
    assert_eq!(report.folders[0].fetched, 1);
    assert_eq!(read_index(&store, "inbox").unwrap().keys().copied().collect::<Vec<_>>(), vec![1, 2, 3, 4]);
}

#[test]
fn a_message_that_is_deleted_here_is_not_downloaded_again() {
    let dir = TempDir::new("pop3-deleted-here");
    let store = MailStore::new(dir.folder());
    let server = Maildrop::with(&[1, 2]);
    let mut first = source(&server, &store, false).unwrap();
    sync_account(&mut first, &store, &options(), &mut |_| true).unwrap();
    first.close();
    // The reader deletes message 1: its line and its file are gone.
    let mut index = read_index(&store, "inbox").unwrap();
    let gone = index.remove(&1).unwrap();
    store.delete(&gone.path).unwrap();
    store
        .put(&index_key("inbox"), index_to_jsonl(&index.values().cloned().collect::<Vec<_>>()).as_bytes())
        .unwrap();
    let mut again = source(&server, &store, false).unwrap();
    let report = sync_account(&mut again, &store, &options(), &mut |_| true).unwrap();
    again.close();
    assert_eq!(report.folders[0].fetched, 0, "the server still has it, and it stays deleted here");
    assert_eq!(read_index(&store, "inbox").unwrap().keys().copied().collect::<Vec<_>>(), vec![2]);
}

#[test]
fn delete_after_download_takes_the_messages_off_the_server_when_the_session_ends() {
    let dir = TempDir::new("pop3-delete-after");
    let store = MailStore::new(dir.folder());
    let server = Maildrop::with(&[1, 2]);
    let mut pop = source(&server, &store, true).unwrap();
    let report = sync_account(&mut pop, &store, &options(), &mut |_| true).unwrap();
    assert_eq!(report.folders[0].fetched, 2);
    // Marked, not gone: the server deletes when the session ends.
    assert_eq!(server.borrow().messages.len(), 2);
    assert_eq!(commands(&server, "DELE"), 2);
    pop.close();
    assert_eq!(server.borrow().quits, 1);
    assert!(server.borrow().messages.is_empty(), "both are deleted on the server");
    // And both are here.
    assert_eq!(read_index(&store, "inbox").unwrap().len(), 2);
    // A message that arrives later is a new one, with the next UID.
    server.borrow_mut().messages.push((String::from("id-3"), message(3)));
    let mut next = source(&server, &store, true).unwrap();
    let report = sync_account(&mut next, &store, &options(), &mut |_| true).unwrap();
    next.close();
    assert_eq!(report.folders[0].fetched, 1);
    assert_eq!(read_index(&store, "inbox").unwrap().keys().copied().collect::<Vec<_>>(), vec![1, 2, 3]);
}

#[test]
fn nothing_is_deleted_on_the_server_before_the_download_is_recorded() {
    let dir = TempDir::new("pop3-no-early-delete");
    let store = MailStore::new(dir.folder());
    let server = Maildrop::with(&[1, 2]);
    // The connection breaks while the second message is fetched.
    server.borrow_mut().break_at_retr = Some(2);
    let mut pop = source(&server, &store, true).unwrap();
    let broken = sync_account(&mut pop, &store, &options(), &mut |_| true);
    assert!(broken.is_err(), "the sync did not finish");
    drop(pop);
    assert_eq!(commands(&server, "DELE"), 0, "no deletion was asked for");
    assert_eq!(server.borrow().messages.len(), 2, "and the server lost nothing");
    // The next session downloads both, and deletes them.
    server.borrow_mut().break_at_retr = None;
    let mut pop = source(&server, &store, true).unwrap();
    let report = sync_account(&mut pop, &store, &options(), &mut |_| true).unwrap();
    pop.close();
    assert_eq!(report.folders[0].fetched, 2);
    assert!(server.borrow().messages.is_empty());
}

#[test]
fn a_deletion_that_did_not_go_through_is_asked_for_again_by_the_next_session() {
    let dir = TempDir::new("pop3-retry-delete");
    let store = MailStore::new(dir.folder());
    let server = Maildrop::with(&[1]);
    let mut pop = source(&server, &store, true).unwrap();
    sync_account(&mut pop, &store, &options(), &mut |_| true).unwrap();
    // The session ends without QUIT: the server rolls the deletion back.
    drop(pop);
    assert_eq!(server.borrow().messages.len(), 1);
    let mut next = source(&server, &store, true).unwrap();
    let report = sync_account(&mut next, &store, &options(), &mut |_| true).unwrap();
    next.close();
    assert_eq!(report.folders[0].fetched, 0, "it is here already");
    assert!(server.borrow().messages.is_empty(), "and the server's copy goes now");
}

#[test]
fn turning_delete_after_download_on_does_not_delete_what_was_downloaded_before() {
    let dir = TempDir::new("pop3-policy-switch");
    let store = MailStore::new(dir.folder());
    let server = Maildrop::with(&[1, 2]);
    let mut keep = source(&server, &store, false).unwrap();
    sync_account(&mut keep, &store, &options(), &mut |_| true).unwrap();
    keep.close();
    server.borrow_mut().messages.push((String::from("id-3"), message(3)));
    let mut delete = source(&server, &store, true).unwrap();
    sync_account(&mut delete, &store, &options(), &mut |_| true).unwrap();
    delete.close();
    let left: Vec<String> = server.borrow().messages.iter().map(|m| m.0.clone()).collect();
    assert_eq!(left, vec![String::from("id-1"), String::from("id-2")], "only the message of the new setting went");
}

#[test]
fn a_message_over_the_limit_stays_on_the_server_and_the_rest_comes() {
    let dir = TempDir::new("pop3-too-big");
    let store = MailStore::new(dir.folder());
    let server = Maildrop::with(&[1, 2]);
    server.borrow_mut().messages[0].1 = vec![b'x'; 5000];
    server.borrow_mut().messages[0].1.extend_from_slice(b"\r\n");
    let mut pop = source(&server, &store, true).unwrap();
    pop.limit_message_size(1000);
    let report = sync_account(&mut pop, &store, &options(), &mut |_| true).unwrap();
    pop.close();
    assert_eq!(report.folders[0].fetched, 1);
    let left: Vec<String> = server.borrow().messages.iter().map(|m| m.0.clone()).collect();
    assert_eq!(left, vec![String::from("id-1")], "the big one is still there, the small one went");
    assert_eq!(pop.left_there(), LeftThere { refused: 0, too_large: 1 });
    // said again as long as it is there, and it comes when it may
    let mut again = source(&server, &store, true).unwrap();
    again.limit_message_size(1000);
    assert_eq!(sync_account(&mut again, &store, &options(), &mut |_| true).unwrap().folders[0].fetched, 0);
    assert_eq!(again.left_there(), LeftThere { refused: 0, too_large: 1 });
    again.close();
    let mut last = source(&server, &store, true).unwrap();
    assert_eq!(sync_account(&mut last, &store, &options(), &mut |_| true).unwrap().folders[0].fetched, 1);
    last.close();
    assert!(server.borrow().messages.is_empty());
}

/// The server said no once: the sync went past the message, and no later one asked for it again.
#[test]
fn a_message_the_server_refuses_once_comes_with_the_next_sync() {
    let dir = TempDir::new("pop3-refused");
    let store = MailStore::new(dir.folder());
    let server = Maildrop::with(&[1, 2]);
    server.borrow_mut().refuse_retr = Some(1);
    let mut pop = source(&server, &store, false).unwrap();
    let report = sync_account(&mut pop, &store, &options(), &mut |_| true).unwrap();
    assert_eq!((report.folders[0].fetched, pop.left_there()), (1, LeftThere { refused: 1, too_large: 0 }));
    pop.close();
    server.borrow_mut().refuse_retr = None;
    for fetched in [1, 0] {
        let mut pop = source(&server, &store, false).unwrap();
        let report = sync_account(&mut pop, &store, &options(), &mut |_| true).unwrap();
        assert_eq!((report.folders[0].fetched, pop.left_there()), (fetched, LeftThere::default()));
        pop.close();
    }
}

#[test]
fn a_server_without_uidl_is_refused_with_a_reason() {
    let dir = TempDir::new("pop3-no-uidl");
    let store = MailStore::new(dir.folder());
    let server = Maildrop::with(&[1]);
    server.borrow_mut().uidl = false;
    let mut pop = source(&server, &store, false).unwrap();
    let refused = sync_account(&mut pop, &store, &options(), &mut |_| true).unwrap_err();
    assert!(matches!(&refused, SyncError::Protocol(why) if why.contains("UIDL")), "{refused}");
}

#[test]
fn a_file_of_ids_that_cannot_be_read_is_an_error_and_is_left_alone() {
    let dir = TempDir::new("pop3-bad-map");
    let store = MailStore::new(dir.folder());
    store.put(MAP_FILE, b"{ not json").unwrap();
    let server = Maildrop::with(&[1]);
    let Err(refused) = source(&server, &store, false) else {
        panic!("a map that cannot be read must not be taken for a new account");
    };
    assert!(matches!(refused, SyncError::Storage(ref why) if why.contains("downloaded twice")), "{refused}");
    assert_eq!(store.get(MAP_FILE).unwrap(), b"{ not json");
}

#[test]
fn the_account_has_the_inbox_and_asks_for_no_other_folder() {
    let dir = TempDir::new("pop3-inbox-only");
    let store = MailStore::new(dir.folder());
    let server = Maildrop::with(&[]);
    let mut pop = source(&server, &store, false).unwrap();
    let listed = pop.list().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "INBOX");
    assert!(matches!(pop.select("Archive"), Err(SyncError::Protocol(_))));
}

#[test]
fn top_shows_the_header_of_a_message_without_downloading_it() {
    let dir = TempDir::new("pop3-top");
    let store = MailStore::new(dir.folder());
    let server = Maildrop::with(&[1]);
    let mut pop = source(&server, &store, false).unwrap();
    pop.select("INBOX").unwrap();
    let head = pop.preview(1, 0).unwrap().unwrap();
    let head = String::from_utf8_lossy(&head).into_owned();
    assert!(head.contains("Subject: Message 1") && !head.contains("Body 1"), "{head}");
    assert_eq!(pop.preview(99, 0).unwrap(), None);
    assert_eq!(commands(&server, "RETR"), 0);
}

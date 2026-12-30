use std::{
    io::Read,
    net::TcpStream,
    path::PathBuf,
    sync::{Mutex, PoisonError},
};

use azul_storage::testing::TempDir;

use super::*;
use crate::fixtures::{container, keyset, SITE};

/// What the command writes, readable while it runs.
#[derive(Clone, Default)]
struct Terminal(Arc<Mutex<Vec<u8>>>);

impl Terminal {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()).unwrap()
    }
}

impl Write for Terminal {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A preview that runs until it is dropped.
struct Running {
    port: u16,
    terminal: Terminal,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<Result<i32, Failure>>>,
}

impl Running {
    fn start(path: &Path) -> Running {
        azul_testroom::on_free_port(|port| Running::on_a_port(path, port))
    }

    /// The preview when it listens on `port`, or why it ended.
    fn on_a_port(path: &Path, port: u16) -> Result<Running, String> {
        let (terminal, stop) = (Terminal::default(), Arc::new(AtomicBool::new(false)));
        let asked = Asked { path: path.display().to_string(), port, lan: false };
        let thread = {
            let (mut out, stop) = (terminal.clone(), Arc::clone(&stop));
            thread::spawn(move || run(&asked, &mut out, &stop))
        };
        let mut running = Running { port, terminal, stop, thread: Some(thread) };
        running.until("the first lines", || running.terminal.text().contains("Ctrl-C") || running.thread.as_ref().is_some_and(thread::JoinHandle::is_finished));
        if running.terminal.text().contains("Ctrl-C") {
            return Ok(running);
        }
        Err(match running.thread.take().unwrap().join().unwrap() {
            Ok(code) => format!("it ended with {code}"),
            Err(failure) => failure.message.clone(),
        })
    }

    fn until(&self, what: &str, is_so: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        while !is_so() {
            assert!(Instant::now() < end, "{what} did not come: {}", self.terminal.text());
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn get(&self, path: &str, host: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nAccept: text/html\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
        let mut text = String::new();
        stream.read_to_string(&mut text).unwrap();
        text
    }

    fn end(mut self) -> Result<i32, Failure> {
        self.stop.store(true, Ordering::SeqCst);
        self.thread.take().unwrap().join().unwrap()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

const SITE_FILE: &str = "{\"format\": 3, \"site\": {\"name\": \"Look\", \"hosts\": [\"look.test\"], \"kind\": \"static\"}, \"redirects\": [{\"from\": \"/old\", \"to\": \"/\"}]}";

fn folder(dir: &TempDir) -> PathBuf {
    let folder = dir.path().join("site");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("azproxy.json"), SITE_FILE).unwrap();
    std::fs::write(folder.join("index.html"), "<h1>one</h1>").unwrap();
    folder
}

#[test]
fn a_change_reaches_the_next_request_and_a_broken_site_file_keeps_the_last_good_version() {
    let dir = TempDir::new("azproxy-preview");
    let folder = folder(&dir);
    let running = Running::start(&folder);
    let start = running.terminal.text();
    assert_eq!(start, format!("Preview of {}: http://127.0.0.1:{}/\nThe page reloads when a file changes. Stop it with Ctrl-C.\n", folder.display(), running.port));
    let page = running.get("/", "localhost");
    assert!(page.contains("<h1>one</h1>") && page.contains("<script data-turn="), "{page}");
    assert!(running.get("/old", "localhost").contains("Location: /"), "the rules of the site hold");
    assert!(running.get("/", "evil.example").starts_with("HTTP/1.1 421 "));

    std::fs::write(folder.join("index.html"), "<h1>two, longer</h1>").unwrap();
    running.until("the change", || running.get("/", "localhost").contains("<h1>two, longer</h1>"));
    running.until("its line", || running.terminal.text().contains("changed: 1 file\n"));

    std::fs::write(folder.join("azproxy.json"), "{\"format\": 3,").unwrap();
    running.until("the reason", || running.terminal.text().contains("not shown, the last good version stays: "));
    assert!(running.get("/", "localhost").contains("<h1>two, longer</h1>"));
    let news = running.get("/_azl/preview", "localhost");
    assert!(news.contains("azproxy.json") && !news.contains("\"trouble\":null"), "{news}");

    std::fs::write(folder.join("azproxy.json"), SITE_FILE).unwrap();
    running.until("the end of the trouble", || running.get("/_azl/preview", "localhost").contains("\"trouble\":null"));
    assert_eq!(running.end().unwrap(), 0);
}

#[test]
fn a_file_that_is_replaced_is_taken() {
    let dir = TempDir::new("azproxy-preview");
    let file = dir.path().join("page.sdt");
    let put = |version: u64, text: &str| std::fs::write(&file, container(&keyset(), SITE, version, &[("index.html", text.as_bytes())]).0).unwrap();
    put(2, "<h1>two</h1>");
    let running = Running::start(&file);
    assert!(running.get("/", "127.0.0.1").contains("<h1>two</h1>"));
    // An older version is shown as well: nothing here is a release.
    put(1, "<h1>one, an older one</h1>");
    running.until("the other file", || running.get("/", "127.0.0.1").contains("<h1>one, an older one</h1>"));
    assert_eq!(running.end().unwrap(), 0);
}

#[test]
fn what_cannot_be_shown_at_the_start_ends_the_command() {
    let dir = TempDir::new("azproxy-preview");
    let started = |path: &Path| run(&Asked { path: path.display().to_string(), port: 1, lan: false }, &mut Vec::new(), &AtomicBool::new(false)).unwrap_err();
    assert_eq!(started(&dir.path().join("none")).code, "preview-path");
    std::fs::write(dir.path().join("index.html"), "x").unwrap();
    let refused = started(dir.path());
    assert!(refused.exit == 2 && refused.message.contains("template init"), "{refused:?}");
}

#[test]
fn it_listens_on_this_computer_and_with_lan_on_the_network() {
    let found: IpAddr = "192.168.1.20".parse().unwrap();
    assert_eq!(listens_on(false, Some(found)).unwrap(), (IpAddr::V4(Ipv4Addr::LOCALHOST), Exposure::ThisComputer));
    assert_eq!(listens_on(true, Some(found)).unwrap(), (found, Exposure::LocalNetwork));
    assert_eq!(listens_on(true, None).unwrap_err().code, "no-lan-address");
}

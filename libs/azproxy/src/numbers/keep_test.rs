use std::{
    io::{Read as _, Write as _},
    net::{SocketAddr, TcpStream},
    sync::atomic::AtomicU64,
};

use azlin_metrics::tally::{
    count::{self, crowds, names, times},
    view::View,
};
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    config::Config,
    fixtures::{container, keyset, small_site, SITE},
    limits::Limits,
    numbers_command,
};

/// 2026-12-22 13:05 UTC
const NOW: u64 = 1_797_944_700;
static AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:146.0) Gecko/20100101 Firefox/146.0";

struct Bed {
    dir: TempDir,
    proxy: Store,
    clock: Clock,
    time: Arc<AtomicU64>,
}

fn bed() -> Bed {
    let dir = TempDir::new("azproxy-numbers");
    let keys = keyset();
    let proxy = Store::new(dir.path().join("state"));
    azdrive_cli::tools::perm::make_private_dir(proxy.root()).unwrap();
    azdrive_cli::tools::perm::write_file(&proxy.bridge_key_file(), keys.bridge.to_text().as_bytes(), 0o600, true).unwrap();
    let store = proxy.ensure_site("pages.test").unwrap();
    let (bytes, _) = container(&keys, SITE, 1, &small_site());
    let file = dir.path().join("one.sdt");
    std::fs::write(&file, bytes).unwrap();
    crate::push::accept(&store, &Limits::default(), 1, &file, crate::push::Put::AsSet).unwrap();
    let time = Arc::new(AtomicU64::new(NOW));
    let clock: Clock = Arc::new({
        let time = Arc::clone(&time);
        move || time.load(Ordering::SeqCst)
    });
    Bed { dir, proxy, clock, time }
}

fn ask(addr: SocketAddr, path: &str, more: &str) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: pages.test\r\nConnection: close\r\nUser-Agent: {AGENT}\r\n{more}\r\n").as_bytes()).unwrap();
    let mut out = String::new();
    let _ = stream.read_to_string(&mut out);
    out
}

/// Every file under a folder with its bytes.
fn files(dir: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).unwrap().filter_map(Result::ok) {
        if entry.path().is_dir() {
            out.extend(files(&entry.path()));
        } else {
            out.push((entry.path(), fs::read(entry.path()).unwrap()));
        }
    }
    out
}

fn local() -> Config {
    Config { bind: "127.0.0.1".to_string(), port: 0, ..Config::default() }
}

#[test]
fn what_visitors_do_is_in_the_numbers_and_who_they_are_is_in_no_file() {
    let bed = bed();
    let started = crate::serve::start(&crate::store::rooms::NetworkRoom::of_test(&bed.proxy), &local(), &Limits::default(), &bed.clock, &mut |_| {}).unwrap();
    let keys = Keys::default();
    let mut keeper = Keeper::new(&bed.proxy, &started.fleet.sites, &keys, server_id(&bed.proxy).unwrap());
    keeper.fold(NOW, 1, true);
    for _ in 0..4 {
        assert!(ask(started.addr, "/?q=krankheit", "Cookie: session=geheim42\r\nReferer: https://news.example/felix?mail=x\r\n").starts_with("HTTP/1.1 200 "));
    }
    assert!(ask(started.addr, "/style.css", "").starts_with("HTTP/1.1 200 "));
    assert!(ask(started.addr, "/nope/geheim42", "").starts_with("HTTP/1.1 404 "));
    keeper.fold(NOW + 1, 1, true);
    keeper.save(NOW + 1, true).unwrap();
    let view = numbers_command::view(&bed.proxy, "pages.test", 1, NOW).unwrap();
    let total = &view.all.total;
    assert_eq!((total.get(count::REQUESTS), total.get(count::PAGES), total.get(count::ANSWERED), total.get(count::REFUSED)), (6, 4, 5, 1));
    assert_eq!(total.get(count::BYTES), 0, "the size of one small page would name it: whole MiB only");
    assert_eq!((total.crowds[&crowds::PEOPLE], total.times.contains_key(&times::ANSWER)), (1, true));
    assert_eq!(view.names[&names::PATHS].best, [], "one visitor is not enough for a name");
    let secrets: [&[u8]; 7] = [b"127.0.0.1", b"Firefox", b"geheim42", b"krankheit", b"news.example", b"felix", &[127, 0, 0, 1]];
    let folder = bed.proxy.site("pages.test").unwrap().numbers_dir();
    let written = files(&folder);
    assert_eq!(written.len(), 2, "the id of the folder and the day");
    for (path, bytes) in &written {
        for secret in secrets {
            assert!(!bytes.windows(secret.len()).any(|part| part == secret), "{} has {:?}", path.display(), String::from_utf8_lossy(secret));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(written.iter().all(|(path, _)| fs::metadata(path).unwrap().permissions().mode() & 0o077 == 0));
        assert_eq!(fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
    }
    started.stop();
}

#[test]
fn serve_writes_the_last_minute_when_it_ends_and_the_next_start_goes_on() {
    let bed = bed();
    let sites = Sites::new();
    let run = |requests: u64| {
        let shared = Arc::new(Shared::new(None));
        sites.add("pages.test", Arc::clone(&shared));
        let stop = AtomicBool::new(false);
        thread::scope(|scope| {
            let (proxy, clock, sites, stop) = (&bed.proxy, &bed.clock, &sites, &stop);
            let keeper = scope.spawn(move || run_quiet(proxy, sites, clock, stop));
            while shared.numbers.book(ServerId::default()).cells.is_empty() {
                thread::sleep(Duration::from_millis(20));
            }
            for _ in 0..requests {
                shared.numbers.add(super::super::lane_here(), count::REQUESTS, 1);
            }
            stop.store(true, Ordering::SeqCst);
            assert_eq!(keeper.join().unwrap(), Vec::<String>::new());
        });
    };
    run(5);
    run(7);
    let requests = |view: &View| view.all.total.get(count::REQUESTS);
    assert_eq!(requests(&numbers_command::view(&bed.proxy, "pages.test", 1, NOW).unwrap()), 12);
    bed.time.fetch_add(86_400, Ordering::SeqCst);
    run(1);
    assert_eq!(requests(&numbers_command::view(&bed.proxy, "pages.test", 7, NOW + 86_400).unwrap()), 13);
}

fn run_quiet(proxy: &Store, sites: &Sites, clock: &Clock, stop: &AtomicBool) -> Vec<String> {
    let mut lines = Vec::new();
    super::run(proxy, sites, None, clock, stop, &mut |line| lines.push(line.to_string()));
    lines
}

#[test]
fn a_site_that_was_removed_gets_no_folder_and_a_new_one_is_kept() {
    let bed = bed();
    let sites = Sites::new();
    let keys = Keys::default();
    let mut keeper = Keeper::new(&bed.proxy, &sites, &keys, ServerId([1; 8]));
    sites.add("pages.test", Arc::new(Shared::new(None)));
    keeper.fold(NOW, 1, true);
    keeper.save(NOW, true).unwrap();
    let folder = bed.proxy.site("pages.test").unwrap();
    assert!(folder.numbers_dir().is_dir());
    fs::rename(folder.root(), bed.dir.path().join("gone")).unwrap();
    keeper.fold(NOW + 1, 1, true);
    keeper.save(NOW + 1, true).unwrap();
    assert!(!folder.root().exists(), "the site would be there again");
    sites.remove("pages.test");
    let store = bed.proxy.ensure_site("new.test").unwrap();
    sites.add("new.test", Arc::new(Shared::new(None)));
    keeper.fold(NOW + 2, 1, true);
    keeper.save(NOW + 2, true).unwrap();
    assert_eq!(files(&store.numbers_dir()).len(), 2);
}

#[test]
fn a_site_is_written_once_a_minute_and_a_quiet_one_every_ten() {
    let bed = bed();
    let sites = Sites::new();
    let keys = Keys::default();
    let mut keeper = Keeper::new(&bed.proxy, &sites, &keys, ServerId([1; 8]));
    let shared = Arc::new(Shared::new(None));
    sites.add("pages.test", Arc::clone(&shared));
    let file = bed.proxy.site("pages.test").unwrap().numbers_dir().join("2026-12-22.azn");
    let mut writes = Vec::new();
    let mut last = Vec::new();
    for second in 0..1_500u64 {
        if second == 100 {
            shared.numbers.add(0, count::REQUESTS, 1);
        }
        keeper.fold(NOW + second, 1, true);
        keeper.save(NOW + second, false).unwrap();
        let bytes = fs::read(&file).unwrap_or_default();
        if bytes != last {
            writes.push(second);
            last = bytes;
        }
    }
    assert_eq!(writes, [100, 700, 1_300], "at once when somebody comes after a quiet minute, then every ten minutes");
}

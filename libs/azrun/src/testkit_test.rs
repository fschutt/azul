//! What the tests of this crate share: a scratch folder, and a small HTTP app that the tests start as a process of their own (the
//! test program runs itself with the test `fake_app_entry`, which is then the app).
//!
//! The app answers by path: `/health`, `/ok`, `/echo` (the request as text), `/slow?ms=N`, `/big?n=N`, `/nolen?n=N` (a body that
//! ends with the connection), `/die` (the process exits), `/hang` (no answer), `/headers` (the headers an app sets that the runner
//! removes or keeps), `/env?name=NAME`, `/pid`. The file `unhealthy` in the folder named by `AZRUN_FAKE_APP_FLAGS` makes `/health`
//! answer 500.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

/// A folder that is removed when this is dropped.
pub struct Scratch(PathBuf);

impl Scratch {
    #[must_use]
    pub fn new(name: &str) -> Scratch {
        let unique = format!("azrun-{name}-{}-{}", std::process::id(), crate::logs::now());
        let dir = std::env::temp_dir().join(unique);
        let mut dir = dir;
        let mut n = 0;
        while dir.exists() {
            n += 1;
            dir = std::env::temp_dir().join(format!("azrun-{name}-{}-{}-{n}", std::process::id(), crate::logs::now()));
        }
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The command that starts the fake app: this test program, running the test `fake_app_entry`.
#[must_use]
pub fn fake_app_command() -> Vec<String> {
    vec![std::env::current_exe().unwrap().display().to_string(), "fake_app_entry".to_string(), "--nocapture".to_string(), "--test-threads".to_string(), "1".to_string()]
}

/// An `sdt.toml` of the author's form for a site that runs the fake app (the port comes in `AZRUN_FAKE_APP_PORT`).
#[must_use]
pub fn author_toml(host: &str, limits: &str, extra: &str) -> String {
    author_toml_env(host, limits, "", extra)
}

/// [`author_toml`] with more lines in `[run.env]`.
#[must_use]
pub fn author_toml_env(host: &str, limits: &str, env_extra: &str, extra: &str) -> String {
    author_toml_full(host, limits, "", env_extra, extra)
}

/// [`author_toml_env`] with more lines in `[run]` (`overlap = true`).
#[must_use]
pub fn author_toml_full(host: &str, limits: &str, run_extra: &str, env_extra: &str, extra: &str) -> String {
    let command: Vec<String> = fake_app_command().iter().map(|word| format!("{word:?}")).collect();
    format!(
        "format = 2\n[site]\nname = \"Test\"\nhosts = [\"{host}\"]\nkind = \"wasix\"\n[run]\nmodule = \"files/app.wasm\"\ncommand = [{}]\nworkdir = \"/app\"\nsecrets = [\"APP_SECRET\"]\n{run_extra}\nlimits = {{ {limits} }}\n\
         [run.env]\nAZRUN_FAKE_APP_PORT = \"${{PORT}}\"\nAZRUN_TEST_SECRET = \"${{secret:APP_SECRET}}\"\nHOST_SEEN = \"${{HOST}}\"\n{env_extra}\n\
         [[run.mount]]\nguest = \"/app\"\nfrom = \"tree\"\n[[run.mount]]\nguest = \"/data/db\"\npersist = \"db\"\nquota_mb = 1\nexclusive = true\n\
         [health]\npath = \"/health\"\nexpect = [200]\nwait_seconds = 20\ninterval_seconds = 5\nfail_after = 2\n{extra}",
        command.join(", ")
    )
}

fn respond(stream: &mut TcpStream, status: &str, headers: &[(&str, &str)], body: &[u8], with_length: bool) {
    let mut head = format!("HTTP/1.1 {status}\r\nConnection: close\r\n");
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if with_length {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn serve_one(mut stream: TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        headers.push(line.trim_end().to_string());
    }
    let length = headers.iter().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").and_then(|value| value.trim().parse::<usize>().ok())).unwrap_or(0);
    let mut body = vec![0u8; length];
    let _ = reader.read_exact(&mut body);
    let mut words = request_line.split_whitespace();
    let (method, target) = (words.next().unwrap_or(""), words.next().unwrap_or("/"));
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let number = |key: &str| query.split('&').find_map(|pair| pair.strip_prefix(&format!("{key}="))).and_then(|value| value.parse::<usize>().ok()).unwrap_or(0);
    match path {
        "/health" => {
            let flags = std::env::var("AZRUN_FAKE_APP_FLAGS").unwrap_or_default();
            if !flags.is_empty() && Path::new(&flags).join("unhealthy").exists() {
                respond(&mut stream, "500 Internal Server Error", &[], b"unhealthy", true);
            } else {
                respond(&mut stream, "200 OK", &[], b"ok", true);
            }
        }
        "/ok" => respond(&mut stream, "200 OK", &[("Content-Type", "text/plain")], b"ok", true),
        "/echo" => {
            let mut text = format!("{method} {target}\n");
            for header in &headers {
                text.push_str(header);
                text.push('\n');
            }
            text.push('\n');
            let mut bytes = text.into_bytes();
            bytes.extend_from_slice(&body);
            respond(&mut stream, "200 OK", &[("Content-Type", "text/plain")], &bytes, true);
        }
        "/slow" => {
            thread::sleep(Duration::from_millis(number("ms") as u64));
            respond(&mut stream, "200 OK", &[], b"slow", true);
        }
        "/big" => respond(&mut stream, "200 OK", &[("Content-Type", "text/plain")], &vec![b'x'; number("n")], true),
        "/nolen" => respond(&mut stream, "200 OK", &[("Content-Type", "text/plain")], &vec![b'y'; number("n")], false),
        "/die" => std::process::exit(3),
        "/hang" => thread::sleep(Duration::from_secs(3600)),
        "/headers" => respond(&mut stream, "200 OK", &[("X-Powered-By", "fake"), ("Server", "fake"), ("Set-Cookie", "a=b; Path=/"), ("Set-Cookie", "c=d"), ("X-Kept", "yes")], b"headers", true),
        "/env" => {
            let name = query.strip_prefix("name=").unwrap_or("");
            respond(&mut stream, "200 OK", &[], std::env::var(name).unwrap_or_default().as_bytes(), true);
        }
        "/pid" => respond(&mut stream, "200 OK", &[], std::process::id().to_string().as_bytes(), true),
        _ => respond(&mut stream, "404 Not Found", &[], b"no such path", true),
    }
}

/// Runs only when the test program was started as the fake app (`AZRUN_FAKE_APP_PORT` is set); a plain test run returns at once.
#[test]
fn fake_app_entry() {
    let Ok(port) = std::env::var("AZRUN_FAKE_APP_PORT") else { return };
    let Ok(port) = port.parse::<u16>() else { return };
    if let Ok(delay) = std::env::var("AZRUN_FAKE_APP_START_DELAY_MS") {
        thread::sleep(Duration::from_millis(delay.parse().unwrap_or(0)));
    }
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    for stream in listener.incoming().flatten() {
        thread::spawn(move || serve_one(stream));
    }
}

/// Runs only as a job (`AZRUN_FAKE_JOB_DIR` is set). The last word of the command says what it does: `ok` writes a file in the folder,
/// `fail` exits with 3, `sleep` waits for half a minute, `hold` writes `hold.started`, waits a second and writes `hold.ended`,
/// `append` adds a line to `count.txt`, `env` writes the environment it was given into `env.txt`.
#[test]
fn fake_job_entry() {
    let Ok(dir) = std::env::var("AZRUN_FAKE_JOB_DIR") else { return };
    let dir = PathBuf::from(dir);
    let mode = std::env::args().last().unwrap_or_default();
    match mode.strip_prefix("jobmode-").unwrap_or("") {
        "ok" => std::fs::write(dir.join("ok.ran"), "ran").unwrap(),
        "fail" => std::process::exit(3),
        "sleep" => thread::sleep(Duration::from_secs(30)),
        "hold" => {
            std::fs::write(dir.join("hold.started"), "x").unwrap();
            thread::sleep(Duration::from_secs(1));
            std::fs::write(dir.join("hold.ended"), "x").unwrap();
        }
        "append" => {
            let mut file = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("count.txt")).unwrap();
            writeln!(file, "x").unwrap();
        }
        "env" => {
            let mut text = String::new();
            for name in ["HOST_SEEN", "AZRUN_TEST_SECRET", "AZRUN_FAKE_APP_PORT", "USER"] {
                text.push_str(&format!("{name}={}\n", std::env::var(name).unwrap_or_else(|_| "-".to_string())));
            }
            std::fs::write(dir.join("env.txt"), text).unwrap();
        }
        _ => {}
    }
}

#[test]
fn a_scratch_folder_exists_while_it_lives_and_is_gone_after() {
    let path;
    {
        let scratch = Scratch::new("kit");
        path = scratch.path().to_path_buf();
        assert!(path.is_dir());
    }
    assert!(!path.exists());
}

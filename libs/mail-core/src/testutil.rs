//! Test helpers shared by the modules' tests.

/// A folder of its own under the system's temporary folder, removed when dropped (the one
/// copy, azlin-storage's).
pub use azul_storage::testing::TempDir;

/// AzMail's use of a [`TempDir`].
pub trait MailFolder {
    /// The folder as the root of a drive of its own (no manifest): the AzMail folder or an
    /// account's folder the tests write through `MailStore`.
    fn folder(&self) -> crate::store::DriveFolder;
}

impl MailFolder for TempDir {
    fn folder(&self) -> crate::store::DriveFolder {
        crate::store::DriveFolder::outside(self.0.clone())
    }
}

// ==== a file that cannot be read ====

/// Takes away the permission to read `file`: the stand-in for a failing disk, or for a virus scanner
/// that holds a file - a read that fails and is NO "not found" (a folder where the file belongs reads
/// as not found, so it is no stand-in). Where the failure cannot be made - not Unix, or a process
/// that reads anything (root) - the test FAILS, with the reason: a test about a read that fails
/// that returned early was a pass that asserted nothing, on exactly the runners (a Windows scanner,
/// CI as root) where the case is real (X-DELTA-APPS3-11). Give the permission back with
/// [`make_readable`].
///
/// # Panics
///
/// When the read cannot be made to fail here.
pub fn make_unreadable(file: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o000)).unwrap_or_else(|e| {
            panic!(
                "this test needs a file whose read fails, and the permission of {} cannot be taken away: {e}",
                file.display()
            )
        });
        if std::fs::read(file).is_ok() {
            make_readable(file);
            panic!(
                "this test needs a file whose read fails, and this process reads {} without the permission (root?): run it as an ordinary user",
                file.display()
            );
        }
    }
    #[cfg(not(unix))]
    {
        panic!(
            "this test needs a file whose read fails, and there are no Unix file permissions here to make one ({}): the stand-in for this platform (a file held open with no sharing) is not built",
            file.display()
        );
    }
}

/// Gives back the permission [`make_unreadable`] took.
pub fn make_readable(file: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600)) {
            eprintln!(
                "the permission of {} could not be given back: {e}",
                file.display()
            );
        }
    }
    #[cfg(not(unix))]
    {
        let _ = file;
    }
}

// ==== a mail that waits in the drive ====

/// Turns the incoming mail of the encrypted drive `drive` on, as an app does it with the drive key in `keyring`, and puts `raw` into
/// the drive's bucket as the mail server of the drive does: sealed, for the inbox, with the second `received` and the flags
/// `keywords` (`$seen`).
///
/// # Panics
///
/// When a step fails.
#[cfg(feature = "encryption")]
pub fn leave_a_mail(
    bucket: &dyn azul_storage::Drive,
    keyring: &dyn azul_storage::keyring::KeyringStore,
    drive: &str,
    received: u64,
    keywords: &[&str],
    raw: &[u8],
) {
    use azlin_drop::{handover, plain, seal, DropMeta, Folder, Seeded};
    use azul_storage::crypto::{device, hybrid_drop};
    let drive_key = device::load_drive_key(keyring, drive).unwrap().unwrap();
    // What an app asks before it turns incoming mail on: the key permit's `DropKey`.
    let permit = device::drop_key_permit(bucket, keyring, drive, &drive_key).unwrap();
    let record = hybrid_drop::enable(&permit, bucket, &drive_key, drive).unwrap();
    let mut random = Seeded::new(raw);
    let name = handover::new_name(&mut random).unwrap();
    let keywords: Vec<String> = keywords.iter().map(|k| (*k).to_string()).collect();
    let mail = plain::encode(&DropMeta::new(received, Folder::Inbox, &keywords), raw).unwrap();
    let to = record.to_public().unwrap();
    let sealed = seal::seal(&to, &hybrid_drop::context_of(&name), &mail, &mut random).unwrap();
    bucket.put(&handover::object_key(&name).unwrap(), &sealed).unwrap();
}

// ==== a one-connection SMTP server on this computer, for the clients' tests ====

/// What the test sink offers and answers. `Default`: the name and nothing else after EHLO,
/// every command taken.
#[derive(Debug, Clone, Default)]
pub struct SinkScript {
    /// The EHLO lines after the server's name (`8BITMIME`, `AUTH PLAIN LOGIN`, `STARTTLS`).
    pub ehlo: Vec<String>,
    /// The user name and the password / token a sign-in must give; `None`: every sign-in is
    /// refused.
    pub accept: Option<(String, String)>,
    /// The answer to `RCPT TO:<address>` by address (lower case); others get 250.
    pub rcpt: Vec<(String, String)>,
    /// The answer to the end of the data; `None`: `250 2.0.0 queued`.
    pub data_reply: Option<String>,
}

/// What the sink saw.
#[derive(Debug, Default)]
pub struct SinkSession {
    /// Every command line as it came (an AUTH's continuation lines included).
    pub commands: Vec<String>,
    /// The message, the dot-stuffing undone.
    pub message: String,
    /// Each sign-in: the mechanism, the user name and the secret it carried.
    pub sign_ins: Vec<(String, String, String)>,
}

/// Starts the sink on a free port of 127.0.0.1 for one connection; the session comes through
/// the channel when the client has gone.
pub fn spawn_smtp_sink(script: SinkScript) -> (u16, std::sync::mpsc::Receiver<SinkSession>) {
    use std::io::{BufRead, BufReader, Write};

    use base64::Engine;

    /// One line without its line end, recorded; `None` when the client has gone.
    fn read_line(
        reader: &mut BufReader<std::net::TcpStream>,
        session: &mut SinkSession,
    ) -> Option<String> {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return None;
        }
        let line = line.trim_end_matches(['\r', '\n']).to_string();
        session.commands.push(line.clone());
        Some(line)
    }

    fn decode(text: &str) -> String {
        base64::engine::general_purpose::STANDARD
            .decode(text.trim())
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default()
    }

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let Ok((stream, _)) = listener.accept() else {
            return;
        };
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(10)));
        let mut out = stream.try_clone().unwrap();
        let mut reader = BufReader::new(stream);
        let mut session = SinkSession::default();
        let _ = out.write_all(b"220 azmail-test-sink ESMTP\r\n");
        while let Some(line) = read_line(&mut reader, &mut session) {
            let upper = line.to_ascii_uppercase();
            let answer: String = if upper.starts_with("EHLO") {
                let mut lines = vec![String::from("azmail-test-sink")];
                lines.extend(script.ehlo.iter().cloned());
                let last = lines.len() - 1;
                lines
                    .iter()
                    .enumerate()
                    .map(|(i, l)| format!("250{}{l}\r\n", if i == last { ' ' } else { '-' }))
                    .collect()
            } else if upper.starts_with("AUTH ") {
                let mut words = line.split_whitespace().skip(1);
                let mechanism = words.next().unwrap_or("").to_ascii_uppercase();
                let initial = words.next().map(str::to_string);
                let (user, secret) = match mechanism.as_str() {
                    "PLAIN" => {
                        let response = match initial {
                            Some(response) => response,
                            None => {
                                let _ = out.write_all(b"334 \r\n");
                                read_line(&mut reader, &mut session).unwrap_or_default()
                            }
                        };
                        let decoded = decode(&response);
                        let mut parts = decoded.split('\0').skip(1);
                        (
                            parts.next().unwrap_or("").to_string(),
                            parts.next().unwrap_or("").to_string(),
                        )
                    }
                    "LOGIN" => {
                        let _ = out.write_all(b"334 VXNlcm5hbWU6\r\n");
                        let user =
                            decode(&read_line(&mut reader, &mut session).unwrap_or_default());
                        let _ = out.write_all(b"334 UGFzc3dvcmQ6\r\n");
                        let secret =
                            decode(&read_line(&mut reader, &mut session).unwrap_or_default());
                        (user, secret)
                    }
                    "XOAUTH2" => {
                        let decoded = decode(&initial.unwrap_or_default());
                        let field = |name: &str| {
                            decoded
                                .split('\x01')
                                .find_map(|f| f.strip_prefix(name))
                                .unwrap_or("")
                                .to_string()
                        };
                        (field("user="), field("auth=Bearer "))
                    }
                    _ => (String::new(), String::new()),
                };
                let taken = script
                    .accept
                    .as_ref()
                    .is_some_and(|(u, s)| *u == user && *s == secret);
                session.sign_ins.push((mechanism.clone(), user, secret));
                if taken {
                    String::from("235 2.7.0 Authentication successful\r\n")
                } else if mechanism == "XOAUTH2" {
                    // Google's way: an error report as a challenge, then 535 after the
                    // client's empty line.
                    let _ = out.write_all(b"334 eyJzdGF0dXMiOiI0MDEifQ==\r\n");
                    let _ = read_line(&mut reader, &mut session);
                    String::from("535 5.7.8 Username and Password not accepted\r\n")
                } else {
                    String::from("535 5.7.8 Username and Password not accepted\r\n")
                }
            } else if upper.starts_with("RCPT TO:") {
                let address = line[8..]
                    .trim()
                    .trim_start_matches('<')
                    .split('>')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                match script.rcpt.iter().find(|(a, _)| *a == address) {
                    Some((_, reply)) => format!("{reply}\r\n"),
                    None => String::from("250 2.1.5 OK\r\n"),
                }
            } else if upper == "DATA" {
                let _ = out.write_all(b"354 go ahead\r\n");
                loop {
                    let mut l = String::new();
                    if reader.read_line(&mut l).unwrap_or(0) == 0 || l == ".\r\n" {
                        break;
                    }
                    session.message.push_str(l.strip_prefix('.').unwrap_or(&l));
                }
                match &script.data_reply {
                    Some(reply) => format!("{reply}\r\n"),
                    None => String::from("250 2.0.0 queued\r\n"),
                }
            } else if upper == "QUIT" {
                let _ = out.write_all(b"221 2.0.0 bye\r\n");
                break;
            } else {
                String::from("250 2.0.0 OK\r\n")
            };
            let _ = out.write_all(answer.as_bytes());
        }
        let _ = tx.send(session);
    });
    (port, rx)
}

// ==== an HTTP client for a test server on this computer ====

/// An HTTP client that speaks plain `http://` to a server on this computer, one connection a request: what a test
/// of the JMAP client gives it, where the program's own client (TLS, the app's roots) is the engine's. It refuses
/// every other host, so that a test can never send a password to the network.
pub struct LoopbackHttp;

impl azul_storage::Transport for LoopbackHttp {
    fn send(&self, call: &azul_storage::HttpCall) -> Result<azul_storage::HttpReply, String> {
        use std::io::{Read, Write};

        let rest = call
            .url
            .strip_prefix("http://")
            .ok_or_else(|| format!("{:?}: the loopback client speaks http only", call.url))?;
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let host = authority.rsplit_once(':').map_or(authority, |(h, _)| h);
        if !crate::account::is_loopback_host(host) {
            return Err(format!("{host}: the loopback client speaks to this computer only"));
        }
        let address = if authority.contains(':') { authority.to_string() } else { format!("{authority}:80") };
        let mut tcp = std::net::TcpStream::connect(&address).map_err(|e| format!("{address}: {e}"))?;
        let timeout = Some(std::time::Duration::from_secs(120));
        let _ = tcp.set_read_timeout(timeout);
        let _ = tcp.set_write_timeout(timeout);
        tcp.write_all(&azul_storage::http1::encode_request(call)?)
            .map_err(|e| format!("{address}: {e}"))?;
        let mut answer = Vec::new();
        tcp.read_to_end(&mut answer).map_err(|e| format!("{address}: {e}"))?;
        azul_storage::http1::decode_reply(&answer, call.method == azul_storage::Method::Head)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// X-DELTA-APPS3-11, RED on the code before: `make_unreadable` answered `false` where the
    /// failure could not be made and its 15 callers `return`ed - passes that asserted nothing. A
    /// setup that cannot make the read fail now FAILS the test, naming why.
    #[test]
    #[should_panic(expected = "this test needs a file whose read fails")]
    fn x_delta_apps3_11_a_setup_that_cannot_make_the_read_fail_fails_the_test() {
        let dir = TempDir::new("unreadable-missing");
        make_unreadable(&dir.0.join("not-there"));
    }

    /// The case the callers rely on: the file is there, its read fails and is no "not found", and
    /// the permission comes back.
    #[cfg(unix)]
    #[test]
    fn x_delta_apps3_11_an_unreadable_file_fails_its_read_and_reads_again_when_given_back() {
        let dir = TempDir::new("unreadable-ok");
        let file = dir.0.join("f");
        std::fs::write(&file, b"x").unwrap();
        make_unreadable(&file);
        let failure = std::fs::read(&file).unwrap_err();
        assert_ne!(failure.kind(), std::io::ErrorKind::NotFound, "{failure}");
        make_readable(&file);
        assert_eq!(std::fs::read(&file).unwrap(), b"x");
    }
}

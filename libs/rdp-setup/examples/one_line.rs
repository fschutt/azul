//! Runs one line of PowerShell on a Windows server over remote desktop, by hand, for a trial against a real server.
//!
//! ```text
//! one_line 127.0.0.1:33890
//!     prints the certificate of the server, and signs in nowhere
//! one_line 127.0.0.1:33890 --agreed "AB12 ..." --user rdptrial --picture last.bmp
//!     signs in when the server shows that certificate
//! ```
//!
//! The password is the first line of the standard input, and the line of PowerShell the second one. `--picture` names the file for the screen of the server
//! when a step does not come.

use std::io::BufRead;

use azlin_rdp_setup::{look, run, Account, Cancel, Job, Limits, Server, Stop};
use zeroize::Zeroizing;

const USAGE: &str = "usage: one_line HOST[:PORT] [--agreed FINGERPRINT --user USER [--picture FILE]]";

struct Asked {
    server: Server,
    agreed: Option<String>,
    user: Option<String>,
    picture: Option<String>,
}

fn asked() -> Option<Asked> {
    let mut words = std::env::args().skip(1);
    let mut asked = Asked { server: Server::read(&words.next()?)?, agreed: None, user: None, picture: None };
    while let Some(word) = words.next() {
        let value = Some(words.next()?);
        match word.as_str() {
            "--agreed" => asked.agreed = value,
            "--user" => asked.user = value,
            "--picture" => asked.picture = value,
            _ => return None,
        }
    }
    (asked.agreed.is_some() == asked.user.is_some()).then_some(asked)
}

fn say_stop(stop: &Stop, picture: Option<&str>) -> String {
    let seen = match (&stop.picture, picture) {
        (Some(seen), Some(file)) => match std::fs::write(file, seen.bmp()) {
            Ok(()) => format!(", the screen is in {file}"),
            Err(error) => format!(", and the screen could not be written: {error}"),
        },
        (Some(_), None) => ", and --picture would have kept the screen".to_string(),
        (None, _) => String::new(),
    };
    format!("stopped at {:?}: {:?}{seen}", stop.at, stop.why)
}

fn work() -> Result<(), String> {
    let asked = asked().ok_or(USAGE)?;
    let (limits, cancel) = (Limits::default(), Cancel::default());
    let seen = look(&asked.server, &limits, &cancel).map_err(|stop| say_stop(&stop, None))?;
    println!("certificate {}\nkeys agreed: {:?}", seen.certificate.fingerprint(), seen.exchange);
    let (Some(agreed), Some(user)) = (asked.agreed, asked.user) else { return Ok(()) };
    if agreed.trim() != seen.certificate.fingerprint() {
        return Err("this is another certificate than the agreed one: no password was read or sent".to_string());
    }
    let mut input = std::io::stdin().lock();
    let mut next = || {
        let mut text = Zeroizing::new(String::new());
        input.read_line(&mut text).map_err(|error| error.to_string())?;
        Ok::<_, String>(Zeroizing::new(text.trim_end_matches(['\r', '\n']).to_string()))
    };
    let (password, line) = (next()?, next()?);
    let job = Job::new(&line, None, 300).map_err(|no| format!("{no:?}"))?;
    let account = Account { user, domain: None, password };
    let start = std::time::Instant::now();
    let code = run(&asked.server, seen.certificate.hash(), account, job, &limits, &cancel, |event| println!("{:6.1} s  {event:?}", start.elapsed().as_secs_f32())).map_err(|stop| say_stop(&stop, asked.picture.as_deref()))?;
    println!("{:6.1} s  the line ended with {code}", start.elapsed().as_secs_f32());
    Ok(())
}

fn main() {
    if let Err(why) = work() {
        eprintln!("one_line: {why}");
        std::process::exit(1);
    }
}

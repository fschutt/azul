#[path = "../../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use std::{
    io::{BufRead, BufReader, Read},
    net::{TcpListener, UdpSocket},
    path::PathBuf,
    process::{Command, Stdio},
    sync::Arc,
    thread,
};

use serde_json::json;

use super::{
    super::{bed::*, mux::Refusal, plan::{Plan, Who}, Functions},
    *,
};

fn get(method: &str, path: &str) -> Option<(u16, String)> {
    let head = Head { method, path, host: "x", headers: &[], secure: true, address: None };
    answer(&head).map(|answer| (answer.status, answer.headers.iter().find(|(name, _)| name == "Location").map_or(String::new(), |(_, to)| to.clone())))
}

#[test]
fn the_script_has_one_name_for_its_text_and_every_older_name_leads_to_it() {
    assert_eq!(get("GET", &path()), Some((200, String::new())));
    assert_eq!(get("GET", "/_azl/line.js"), Some((302, path())));
    assert_eq!(get("HEAD", "/_azl/line.0123456789abcdef.js"), Some((302, path())));
    assert_eq!(get("POST", "/_azl/line.js"), Some((405, String::new())));
    for other in ["/_azl/line", "/_azl/line.", "/_azl/line..js", "/_azl/line.zz.js", "/_azl/line.0123456789abcdef.css", "/_azl/client.js", "/_azl/line.0123456789abcdefjs", "/line.js"] {
        assert_eq!(get("GET", other), None, "{other}");
    }
    assert!(!SOURCE.contains("eval(") && !SOURCE.contains("innerHTML") && !SOURCE.contains("document.cookie"));
}

fn functions() -> Functions {
    Arc::new(|_, name, input, visitor, _| match name {
        "echo" => Ok(input.to_vec()),
        "who" => Ok(json!({ "signed_in": visitor.signed_in }).to_string().into_bytes()),
        _ => Err(Refusal::new("AZ_DENIED", "no")),
    })
}

/// A site with everything, and two far sides that send back what they get.
fn running() -> (Running, u16) {
    let (tcp, udp) = (TcpListener::bind("127.0.0.1:0").unwrap(), UdpSocket::bind("127.0.0.1:0").unwrap());
    let (port, udp_port) = (tcp.local_addr().unwrap().port(), udp.local_addr().unwrap().port());
    thread::spawn(move || {
        for mut stream in tcp.incoming().flatten() {
            thread::spawn(move || std::io::copy(&mut stream.try_clone().unwrap(), &mut stream).map(|_| stream.shutdown(std::net::Shutdown::Write)));
        }
    });
    thread::spawn(move || {
        let mut buffer = [0; 2_000];
        while let Ok((count, from)) = udp.recv_from(&mut buffer) {
            let _ = udp.send_to(&buffer[..count], from);
        }
    });
    let plan = Plan { tcp: vec![target("far", port, Who::Anyone)], udp: vec![target("time", udp_port, Who::Anyone)], mail: Some(mail_rules(50, 50)) };
    (Bed { plan, functions: Some(functions()), allowed: |_| true, ..Bed::default() }.start(), port)
}

/// Runs a case of `client_page_test.js`; `None` when there is no node here. `opened` is called when the script says that it is open.
fn script(running: &Running, case: &str, token: &str, opened: impl FnOnce()) -> Option<()> {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/line");
    let node = std::env::var_os("AZL_TEST_NODE").unwrap_or_else(|| "node".into());
    let mut command = Command::new(node);
    command.arg(source.join("client_page_test.js")).arg(source.join("client.js")).arg(running.addr.port().to_string()).arg(case);
    if !token.is_empty() {
        command.arg(token);
    }
    let mut child = match command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            leave_out(Needs::Node, "it does not start; AZL_TEST_NODE names another one");
            return None;
        }
        Err(error) => panic!("{error}"),
    };
    let (mut opened, mut last) = (Some(opened), String::new());
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        last = line.unwrap();
        if last == "open" {
            opened.take().unwrap()();
        }
    }
    let mut said = String::new();
    child.stderr.take().unwrap().read_to_string(&mut said).unwrap();
    assert!(child.wait().unwrap().success() && last == "ok", "{case}: {last} {said}");
    Some(())
}

#[test]
fn a_page_does_everything_over_one_socket() {
    let (running, _) = running();
    let Some(()) = script(&running, "everything", "", || {}) else { return };
    assert_eq!(running.mails.lock().unwrap().len(), 1);
}

#[test]
fn the_php_runtime_gets_streams_and_mail() {
    let (running, port) = running();
    running.sign_in(&format!("t:{port}"), person("ann", 7));
    // The token of the script carries the port for this case.
    running.sign_in(&port.to_string(), person("ann", 7));
    let Some(()) = script(&running, "php", &format!("t:{port}"), || {}) else { return };
    let mails = running.mails.lock().unwrap().clone();
    assert_eq!(mails.len(), 1);
    let body = mails[0].1.split("\r\n\r\n").nth(1).unwrap().replace("\r\n", "");
    assert_eq!(String::from_utf8(crate::relay::backend::base64_decode(&body).unwrap()).unwrap(), "eins = zwei drei");
    assert!(mails[0].1.contains("Reply-To: <ann@mail.example>") && mails[0].1.contains("Content-Type: text/html") && !mails[0].1.contains("x@y.example"));
    assert!(mails[0].1.contains(&format!("Subject: =?utf-8?B?{}?=", azlin_sdt::text::base64_std("Grüße an alle".as_bytes()))), "{}", mails[0].1);
}

#[test]
fn a_token_that_has_ended_is_replaced_once() {
    let (running, _) = running();
    running.sign_in("good", person("ann", 7));
    script(&running, "token", "bad/good", || {});
}

#[test]
fn a_line_that_is_switched_off_stays_so_for_the_page() {
    let (running, _) = running();
    let sites = Arc::clone(&running.sites);
    script(&running, "off", "", move || sites.line().switch(HOST, false));
}

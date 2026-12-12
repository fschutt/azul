//! The TLS of the program's HTTP clients: they offer the hybrid groups first, and remember the
//! group a host took. Every request sets timeouts of its own, which makes ureq build a TLS
//! configuration for it; the connector keeps one, so a host that knows `X25519MLKEM768` only is
//! sent a `HelloRetryRequest` by the first request and by no other.

use azul_core::tls_testing::{serve_tls_group_only, TestCa};
use azul_storage::{CallLimits, HttpCall, Method, Transport};

use crate::tools::ping::{Pinger, UreqPinger};
use crate::transport::UreqTransport;

const X25519_MLKEM768: u16 = 0x11EC;

fn roots_of(ca: &TestCa) -> ureq::tls::RootCerts {
    let cert = ureq::tls::Certificate::from_pem(ca.cert_pem.as_bytes()).expect("the root parses");
    ureq::tls::RootCerts::Specific(std::sync::Arc::new(vec![cert]))
}

#[test]
fn a_second_request_starts_with_the_group_the_first_one_ended_with() {
    let ca = TestCa::new("azul test root drive memory");
    let (port, _seen, group, retried) =
        serve_tls_group_only(ca.server_for_loopback(), X25519_MLKEM768);
    let transport = UreqTransport::with_root_certs(roots_of(&ca));
    let call = HttpCall {
        method: Method::Get,
        url: format!("https://127.0.0.1:{port}/bucket"),
        headers: Vec::new(),
        body: Vec::new(),
        content_type: String::new(),
        limits: CallLimits::json(),
    };
    for round in 0..3 {
        assert_eq!(transport.send(&call).expect("the host answers").status, 200);
        assert_eq!(group.recv().expect("group"), X25519_MLKEM768, "round {round}");
        assert_eq!(retried.recv().expect("retry"), round == 0, "round {round}");
    }
}

#[test]
fn a_second_ping_starts_with_the_group_the_first_one_ended_with() {
    let ca = TestCa::new("azul test root ping memory");
    let (port, _seen, group, retried) =
        serve_tls_group_only(ca.server_for_loopback(), X25519_MLKEM768);
    let pinger = UreqPinger::with_root_certs(roots_of(&ca));
    let url = format!("https://127.0.0.1:{port}/ping");
    for round in 0..3 {
        pinger.ping(&url, "").expect("the monitoring host answers");
        assert_eq!(group.recv().expect("group"), X25519_MLKEM768, "round {round}");
        assert_eq!(retried.recv().expect("retry"), round == 0, "round {round}");
    }
}

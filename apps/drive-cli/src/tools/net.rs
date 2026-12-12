//! The one question `backup detect` asks the network: does something answer on this port of this
//! computer? It is a seam like the clock and the runner, so a test says which ports answer.

use std::{
    net::{TcpStream, ToSocketAddrs},
    time::Duration,
};

/// Asks whether a port answers.
pub trait Net {
    /// Whether a TCP connection to `host:port` opens within `timeout`. Nothing is sent.
    fn tcp_open(&self, host: &str, port: u16, timeout: Duration) -> bool;
}

/// The real network.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemNet;

impl Net for SystemNet {
    fn tcp_open(&self, host: &str, port: u16, timeout: Duration) -> bool {
        let Ok(mut addrs) = (host, port).to_socket_addrs() else {
            return false;
        };
        addrs.any(|addr| TcpStream::connect_timeout(&addr, timeout).is_ok())
    }
}

//! A scripted SSH transport for the tests of `install` and `connect`: it shows a fixed host key, answers
//! each script from a list in order, and records what it was asked and what it was sent.

use std::{path::Path, sync::Mutex, time::Duration};

use azworkspace_core::{
    ssh::{HostKey, Output, SshTransport, Target},
    words::{Outcome, Words},
};

/// A transport that answers from a list and records what was asked.
pub struct Scripted {
    pub key: HostKey,
    pub scripts: Mutex<Vec<String>>,
    pub copies: Mutex<Vec<(String, String)>>,
    pub answers: Mutex<Vec<Outcome<Output>>>,
}

/// Standard base64 with padding, as `known_hosts` writes a key.
fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let word = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        for (at, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if at <= chunk.len() {
                out.push(char::from(TABLE[((word >> shift) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The line `known_hosts` holds for an Ed25519 key made of `seed` bytes.
pub fn ed25519_line(host: &str, port: u16, seed: u8) -> String {
    let mut blob = vec![0, 0, 0, 11];
    blob.extend_from_slice(b"ssh-ed25519");
    blob.extend_from_slice(&[0, 0, 0, 32]);
    blob.extend_from_slice(&[seed; 32]);
    let name = azworkspace_core::ssh::known_host_name(host, port);
    format!("{name} ssh-ed25519 {}", base64(&blob))
}

impl Scripted {
    /// A server `host:port` whose host key is made of `seed`.
    pub fn on(host: &str, port: u16, seed: u8) -> Scripted {
        let line = ed25519_line(host, port, seed);
        let fingerprint = azworkspace_core::ssh_keys::fingerprint_of_line(&line).unwrap();
        Scripted { key: HostKey { line, algorithm: "ssh-ed25519".to_string(), fingerprint }, scripts: Mutex::new(Vec::new()), copies: Mutex::new(Vec::new()), answers: Mutex::new(Vec::new()) }
    }

    pub fn new(seed: u8) -> Scripted {
        Scripted::on("example.org", 22, seed)
    }
}

impl SshTransport for Scripted {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Ok(self.key.clone())
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        self.scripts.lock().unwrap().push(script.to_string());
        let mut answers = self.answers.lock().unwrap();
        if answers.is_empty() {
            return Err(Words::new("azworkspace-ssh-failed").arg("host", "x").arg("user", "u"));
        }
        answers.remove(0)
    }

    fn copy_file(&self, _target: &Target, local: &Path, remote: &str, _timeout: Duration) -> Outcome<()> {
        self.copies.lock().unwrap().push((local.display().to_string(), remote.to_string()));
        Ok(())
    }
}

pub fn output(code: i32, stdout: &str, stderr: &str) -> Outcome<Output> {
    Ok(Output { code, stdout: stdout.to_string(), stderr: stderr.to_string(), ..Output::default() })
}

impl Scripted {
    /// The answers, in the order the scripts will be run.
    pub fn answering(self, answers: Vec<Outcome<Output>>) -> Scripted {
        *self.answers.lock().unwrap() = answers;
        self
    }

    pub fn scripts(&self) -> Vec<String> {
        self.scripts.lock().unwrap().clone()
    }

    pub fn copies(&self) -> Vec<(String, String)> {
        self.copies.lock().unwrap().clone()
    }
}

//! What a press on the page of the keys changes on a server or in a file of this computer: a key is replaced on the hosts that use it, a
//! key of the keychain is written back to its file, the first sign-in with the password of a server puts the key there, and passwords
//! are turned off or on.
//!
//! Every one of them starts with a press and runs on a worker. The keychain is read only for the key that the press is about.

use std::{path::Path, sync::Arc};

use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    key_store::{load, KeyStore, MemoryKeyStore},
    limits::Limits,
    ssh::Target,
    ssh_keys::KeyRef,
    ssh_move::{self, RealFs},
    ssh_password, ssh_rotate,
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

use crate::{
    ws::{Services, Sheet, Ws},
    ws_actions::{work, Effect},
    ws_jobs::{target_of, Next, WsJob},
    ws_keystore::KeyringKeys,
    ws_sshkeys::{listed_key, look_job, SshJob, SshSheet},
};

/// What is typed for the keys. A secret is cleared as soon as a job took it.
#[derive(Clone, Default)]
pub(crate) struct SshDrafts {
    pub(crate) password: String,
}

impl std::fmt::Debug for SshDrafts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshDrafts").finish_non_exhaustive()
    }
}

/// The fields of the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SshField {
    /// The password of a server, for the first sign-in.
    Password,
}

impl SshDrafts {
    pub(crate) fn set(&mut self, field: SshField, text: &str) {
        let slot = match field {
            SshField::Password => &mut self.password,
        };
        slot.clear();
        slot.push_str(text);
    }

    #[cfg(test)]
    pub(crate) fn get(&self, field: SshField) -> &str {
        match field {
            SshField::Password => &self.password,
        }
    }
}

/// Takes a secret out of a draft: the draft is empty afterwards.
fn take(text: &mut String) -> Secret {
    let secret = Secret::new(text);
    text.clear();
    secret
}

/// The presses. A key is named by its id on the page, a server by its id in the workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum KeyAct {
    /// "Save as file again": a key of the keychain goes back to the file it was in.
    WriteBack(String),
    ReplaceAsk(String),
    Replace(String),
    FirstLoginAsk(String),
    FirstLogin(String),
    PasswordOffAsk(String),
    PasswordOff(String),
    PasswordOn(String),
}

/// The sheets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum KeySheet {
    Replace { key: String },
    FirstLogin { server: String },
    PasswordOff { server: String },
}

pub(crate) const fn name(sheet: &KeySheet) -> &'static str {
    match sheet {
        KeySheet::Replace { .. } => "ssh-rotate",
        KeySheet::FirstLogin { .. } => "ssh-first-login",
        KeySheet::PasswordOff { .. } => "ssh-password-off",
    }
}

/// Whether a server takes passwords.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Passwords {
    Off,
    On,
}

/// The work.
#[derive(Clone)]
pub(crate) enum KeyJob {
    WriteBack { key: KeyRef, path: String, keyring: Option<Arc<dyn KeyringStore>> },
    Replace { key: String, path: String, public_line: String, hosts: Vec<String> },
    FirstLogin { server: String, target: Target, key: KeyRef, password: Secret, services: Services, keyring: Option<Arc<dyn KeyringStore>> },
    Passwords { server: String, target: Target, to: Passwords, services: Services },
}

/// What the work came to.
#[derive(Clone, Debug)]
pub(crate) enum KeyAnswer {
    WrittenBack { fingerprint: String, result: Result<(), Words> },
    Replaced { key: String, path: String, result: Result<ssh_rotate::Rotated, Words> },
    FirstLogin { server: String, result: Result<(), Words> },
    Passwords { server: String, to: Passwords, result: Result<(), Words> },
}

fn store(keyring: Option<Arc<dyn KeyringStore>>) -> Box<dyn KeyStore> {
    match keyring {
        Some(keyring) => Box::new(KeyringKeys::new(keyring)),
        None => Box::new(MemoryKeyStore::new()),
    }
}

fn job_of(job: KeyJob) -> WsJob {
    WsJob::Ssh(Box::new(SshJob::Key(Box::new(job))))
}

fn open_sheet(ws: &mut Ws, sheet: KeySheet) {
    ws.sheet = Sheet::Ssh(SshSheet::Key(sheet));
}

/// A press.
pub(crate) fn reduce(ws: &mut Ws, act: KeyAct, out: &mut Vec<Effect>) {
    let keyring = ws.services.keyring_for_jobs();
    match act {
        KeyAct::WriteBack(fingerprint) => {
            let Some(moved) = ws.workspace.ssh.moved.iter().find(|moved| moved.key.fingerprint.as_ref() == Some(&fingerprint)) else { return };
            let job = KeyJob::WriteBack { key: moved.key.clone(), path: moved.file.clone(), keyring };
            work(ws, "azworkspace-busy-move", job_of(job), out);
        }
        KeyAct::ReplaceAsk(key) => open_sheet(ws, KeySheet::Replace { key }),
        KeyAct::Replace(id) => {
            ws.sheet = Sheet::None;
            let Some(key) = listed_key(ws, &id) else { return };
            let (Some(path), Some(public_line), Some(hosts)) = (key.file().map(str::to_string), key.public_line.clone(), key.replaced_on()) else { return };
            // a sample has no server to go to
            if ws.services.sample_dns.is_some() || ws.ssh_ui.replacing.contains(&id) {
                return;
            }
            ws.ssh_ui.replacing.push(id.clone());
            work(ws, "azworkspace-busy-rotate", job_of(KeyJob::Replace { key: id, path, public_line, hosts }), out);
        }
        KeyAct::FirstLoginAsk(server) => open_sheet(ws, KeySheet::FirstLogin { server }),
        KeyAct::FirstLogin(server) => {
            ws.sheet = Sheet::None;
            let password = take(&mut ws.ssh_ui.drafts.password);
            let (Some(target), Some(key)) = (target_of(ws, &server), ws.workspace.server(&server).and_then(|s| s.key.clone())) else { return };
            let services = ws.services_for(&server);
            work(ws, "azworkspace-busy-first-login", job_of(KeyJob::FirstLogin { server, target, key, password, services, keyring }), out);
        }
        KeyAct::PasswordOffAsk(server) => open_sheet(ws, KeySheet::PasswordOff { server }),
        KeyAct::PasswordOff(server) => passwords(ws, server, Passwords::Off, out),
        KeyAct::PasswordOn(server) => passwords(ws, server, Passwords::On, out),
    }
}

fn passwords(ws: &mut Ws, server: String, to: Passwords, out: &mut Vec<Effect>) {
    ws.sheet = Sheet::None;
    let Some(target) = target_of(ws, &server) else { return };
    let services = ws.services_for(&server);
    work(ws, "azworkspace-busy-sign-in", job_of(KeyJob::Passwords { server, target, to, services }), out);
}

/// Runs the work.
pub(crate) fn run(job: KeyJob, limits: &Limits) -> KeyAnswer {
    match job {
        KeyJob::WriteBack { key, path, keyring } => KeyAnswer::WrittenBack { result: write_back(&key, &path, keyring), fingerprint: key.fingerprint.unwrap_or_default() },
        KeyJob::Replace { key, path, public_line, hosts } => {
            let result = ssh_rotate::rotate(&ssh_rotate::SshShell, &RealFs, Path::new(&path), &public_line, &hosts);
            KeyAnswer::Replaced { key, path, result }
        }
        KeyJob::FirstLogin { server, target, key, password, services, keyring } => KeyAnswer::FirstLogin { server, result: first_login(&target, &key, password, &services, keyring, limits) },
        KeyJob::Passwords { server, target, to, services } => {
            let result = match to {
                Passwords::Off => ssh_password::turn_off_password(services.ssh.as_ref(), &target, limits),
                Passwords::On => ssh_password::turn_on_password(services.ssh.as_ref(), &target, limits),
            };
            KeyAnswer::Passwords { server, to, result }
        }
    }
}

/// The private key out of the keychain.
fn kept(key: &KeyRef, keyring: Option<Arc<dyn KeyringStore>>) -> Outcome<Secret> {
    let name = key.store_name().ok_or_else(|| Words::new("azworkspace-agent-key-not-kept").arg("key", key.label.as_str()))?;
    load(store(keyring).as_ref(), &name)
}

fn write_back(key: &KeyRef, path: &str, keyring: Option<Arc<dyn KeyringStore>>) -> Outcome<()> {
    ssh_move::write_back(&RealFs, Path::new(path), kept(key, keyring)?.expose())
}

fn first_login(target: &Target, key: &KeyRef, password: Secret, services: &Services, keyring: Option<Arc<dyn KeyringStore>>, limits: &Limits) -> Outcome<()> {
    let secret = kept(key, keyring)?;
    let now = azul_appkit::update::unix_now();
    let with_password = azworkspace_core::ssh_russh::RusshSsh::new(&secret, None, now)?.with_password(password);
    ssh_password::first_login(&with_password, services.ssh.as_ref(), target, key.public_line.as_deref().unwrap_or_default(), limits)
}

fn name_of(ws: &Ws, server: &str) -> String {
    ws.workspace.server(server).map(|s| s.name.clone()).unwrap_or_default()
}

/// An answer. After a change in the folder of the keys the page looks again.
pub(crate) fn apply(ws: &mut Ws, answer: KeyAnswer) -> Next {
    match answer {
        KeyAnswer::WrittenBack { fingerprint, result } => {
            if let Err(words) = result {
                ws.notice = Some(words);
                return Next::nothing();
            }
            if let Some(moved) = ws.workspace.ssh.moved.iter_mut().find(|moved| moved.key.fingerprint.as_ref() == Some(&fingerprint)) {
                moved.progress.deleted = false;
                ws.notice = Some(Words::new("azworkspace-keymove-written-back").arg("path", moved.file.as_str()));
            }
            Next { jobs: look_job(ws).into_iter().collect(), ..Next::save() }
        }
        KeyAnswer::Replaced { key, path, result } => {
            ws.ssh_ui.replacing.retain(|id| *id != key);
            ws.notice = Some(match result {
                Ok(done) if done.replaced => Words::new("azworkspace-rotate-done").arg("path", path.as_str()).arg("type", done.algorithm.as_str()),
                Ok(done) => {
                    let failed: Vec<String> = done.hosts.iter().filter(|h| h.problem.is_some()).map(|h| h.host.clone()).collect();
                    Words::new("azworkspace-rotate-kept").arg("path", path.as_str()).arg("hosts", failed.join(", "))
                }
                Err(words) => words,
            });
            Next { jobs: look_job(ws).into_iter().collect(), ..Next::nothing() }
        }
        KeyAnswer::FirstLogin { server, result } => {
            let name = name_of(ws, &server);
            ws.notice = Some(match result {
                Ok(()) => Words::new("azworkspace-first-login-done").arg("server", name.as_str()),
                Err(words) => words,
            });
            Next::nothing()
        }
        KeyAnswer::Passwords { server, to, result } => {
            let name = name_of(ws, &server);
            ws.notice = Some(match (result, to) {
                (Ok(()), Passwords::Off) => Words::new("azworkspace-password-off-done").arg("server", name.as_str()),
                (Ok(()), Passwords::On) => Words::new("azworkspace-password-on-done").arg("server", name.as_str()),
                (Err(words), Passwords::Off | Passwords::On) => words,
            });
            Next::nothing()
        }
    }
}

#[cfg(test)]
#[path = "ws_key_work_test.rs"]
mod ws_key_work_test;

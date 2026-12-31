//! `azdrive cloud mail-server`: lets a mail server of the person store a copy of each mail in the drive.
//!
//! ```text
//! server$ azdrive deliver key > sender.txt                                 (its public key; no secret)
//! laptop$ azdrive cloud mail-server sender.txt --out ./for-azworkspace.txt
//! ```
//!
//! AzWorkspace takes the line in the second file and writes the settings on the server. The line is a secret, so it goes into a file that
//! this person alone can read, and never onto the screen, where it would stay in the history of the window.
//!
//! `azdrive cloud mail-server` alone says which mail servers there are, and `mail-server REQUEST --end --yes` takes one out. REQUEST is the first
//! eight digits of its file request, as AzWorkspace shows them.
//!
//! With `--domain example.org` (and `--host`, when the server is not `mail.example.org`) the command also writes into the signed log of the team
//! where the server is. Then the AzMail of a colleague finds it, and he types his address and his password alone. A team with addresses at two
//! domains gives the command once for each.

use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use azcloud_kit::{
    devices::{AddressIs, MailAddress, MailChange, MailServer, MailServerStands, NotChanged, RequestIs, ThisDevice},
    state::OutFile,
};
use azlin_deliver::{dropfile::Dropped, letter, proof::Place, setup::SetUp};
use azlin_regbase::RequestId;
use serde_json::json;

use super::{args::Args, servers::text_in, Output};
use crate::mail::account::ServerKey;

static USAGE: &str = "azdrive cloud mail-server <file|-> --out FILE: the first file has what `azdrive deliver key` prints on the mail \
                      server, and FILE gets the line for AzWorkspace. mail-server alone lists the servers, and mail-server REQUEST --end --yes \
                      takes one out. mail-server --domain DOMAIN [--host HOST] tells everybody's AzMail where the server is, and mail-server \
                      [--domain DOMAIN] --end --yes says that there is none any more. Nothing was done";

/// So many digits of a request name it, as AzWorkspace shows them.
const DIGITS: usize = 8;

pub(super) fn mail_server(device: &ThisDevice, args: &Args) -> Result<Output> {
    let address = address_in(args)?;
    match (args.rest(), args.path("--out"), args.on("--end"), address) {
        ([], None, false, None) => Ok(list(&device.mail_servers(device.first_space()?)?, &device.mail_address()?)),
        ([], None, false, Some(address)) => {
            device.tells_mail_address(&MailChange::At(address.clone()))?;
            Ok((json!({"ok": true, "address": address}), found_at(&address)))
        }
        ([], None, true, None) => nowhere(device, None, args.on("--yes")),
        ([], None, true, Some(address)) if args.value("--host").is_none() => {
            nowhere(device, Some(address.domain), args.on("--yes"))
        }
        ([digits], None, true, None) => ends(device, digits, args.on("--yes")),
        ([file], Some(out), false, address) => lets_in(device, file, &out, address.as_ref()),
        _ => bail!(USAGE),
    }
}

/// `--domain` and `--host`. It is read before anything is done.
fn address_in(args: &Args) -> Result<Option<MailAddress>> {
    match (args.value("--domain"), args.value("--host")) {
        (None, None) => Ok(None),
        (None, Some(_)) => bail!("--host needs --domain: the part of the addresses behind the @. Nothing was done"),
        (Some(domain), host) => match MailAddress::of(domain, host) {
            Ok(address) => Ok(Some(address)),
            Err(why) => bail!("--domain and --host: {why}. Nothing was done"),
        },
    }
}

fn found_at(address: &MailAddress) -> String {
    format!(
        "everybody's AzMail finds the mail server of {} at {}. The servers of the storage can read this, and it stays in the log for good.\n",
        address.domain, address.send.host
    )
}

/// Says that the team has no mail server any more, or none for the addresses of `domain`.
fn nowhere(device: &ThisDevice, domain: Option<String>, is_sure: bool) -> Result<Output> {
    let gone = not_found(domain.as_deref());
    if !is_sure {
        bail!("with this {gone}. Nothing was done; with --yes it is");
    }
    let is = device.tells_mail_address(&domain.map_or(MailChange::None, MailChange::Not))?;
    let text = format!("{gone}. Whoever sends through it goes on.\n{}", found(&is));
    Ok((json!({"ok": true, "addresses": of_all(&is)}), text))
}

fn not_found(domain: Option<&str>) -> String {
    let of = domain.map(|domain| format!(" of {domain}")).unwrap_or_default();
    format!("no AzMail finds a mail server{of} any more")
}

/// One line for each mail server that the log names.
fn found(is: &AddressIs) -> String {
    let lines = of_all(is).iter().map(|MailAddress { domain, send, read: _ }| format!("AzMail finds the server of {domain} at {}\n", send.host));
    lines.collect()
}

/// The mail servers that the log names.
fn of_all(is: &AddressIs) -> &[MailAddress] {
    match is {
        AddressIs::Nowhere | AddressIs::NotReadable(_) => &[],
        AddressIs::At(servers) => servers,
    }
}

/// `NotChanged` for the caller, who looks for the fault in it to tell a computer that was taken out from a storage that says no.
fn not_changed(why: NotChanged) -> anyhow::Error {
    match why {
        NotChanged::Fault(why) => why.into(),
        why @ (NotChanged::Refused(_) | NotChanged::NoKey(_)) => why.into(),
    }
}

/// The first digits of a request.
fn short(request: &RequestId) -> String {
    request.to_string().chars().take(DIGITS).collect()
}

fn list(servers: &[MailServerStands], address: &AddressIs) -> Output {
    let line = |server: &MailServerStands| {
        let says = match server.apps.len() {
            0 => ", without a key: let it in once more, or take it out",
            1 => "",
            _ => ", an older key of it still counts",
        };
        format!("mail server {}{says}\n", short(&server.request))
    };
    let rows = servers.iter().map(|server| {
        let apps: Vec<String> = server.apps.iter().map(ToString::to_string).collect();
        json!({"request": server.request.to_string(), "servers": apps})
    });
    let rows: Vec<serde_json::Value> = rows.collect();
    let mut text = if servers.is_empty() { String::from("no mail server may put mails into the drive\n") } else { servers.iter().map(line).collect() };
    let addresses = of_all(address);
    text.push_str(&found(address));
    if let AddressIs::NotReadable(why) = address {
        text.push_str(&format!("the address of the mail server in the log cannot be used: {why}\n"));
    }
    (json!({"ok": true, "mail_servers": rows, "addresses": addresses}), text)
}

/// The one server that these digits name.
fn named(servers: &[MailServerStands], digits: &str) -> Result<RequestId> {
    if digits.len() < DIGITS {
        bail!("{digits}: a mail server is named by the first {DIGITS} digits of its file request, or more. Nothing was done");
    }
    let digits = digits.to_ascii_lowercase();
    let mut found = servers.iter().map(|server| server.request).filter(|request| request.to_string().starts_with(&digits));
    match (found.next(), found.next()) {
        (Some(request), None) => Ok(request),
        (None, _) => bail!("there is no mail server {digits}. azdrive cloud mail-server lists them. Nothing was done"),
        (Some(_), Some(_)) => bail!("two mail servers begin with {digits}: give more digits. Nothing was done"),
    }
}

/// Takes a mail server out.
fn ends(device: &ThisDevice, digits: &str, is_sure: bool) -> Result<Output> {
    let space = device.first_space()?;
    let servers = device.mail_servers(space)?;
    let request = named(&servers, digits)?;
    if !is_sure {
        bail!(
            "this takes the mail server {} out: it stores no mail in the drive any more. The mails that are there stay. Nothing was done; with \
             --yes it is",
            short(&request)
        );
    }
    if servers.len() == 1 {
        // It is the last one, so the addresses go too. That comes first: a server that is out stands in no list for a second try.
        device.tells_mail_address(&MailChange::None)?;
    }
    device.take_mail_server_out(space, request).map_err(not_changed)?;
    let text = format!(
        "the mail server {} is out. The mails that it has stored stay. It goes on trying until you turn the mail copy off on the server.\n",
        short(&request)
    );
    Ok((json!({"ok": true, "request": request.to_string()}), text))
}

fn lets_in(device: &ThisDevice, file: &str, out: &Path, address: Option<&MailAddress>) -> Result<Output> {
    let shown = text_in(file.as_ref())?;
    let sender = letter::sender_from(&shown).ok_or_else(|| {
        anyhow!("{file}: this is not what `azdrive deliver key` prints on the mail server (one line that begins with SENDER=). Nothing was done")
    })?;
    // Before the server is let in: a key that nobody gets is a key too many.
    let out = OutFile::prepare(out).with_context(|| format!("{}", out.display()))?;
    let space = device.first_space()?;
    let made = device.let_mail_server_in(space, &sender).map_err(not_changed)?;
    let (request_is, old_key) = (made.request_is, made.old_key_counts.as_ref().map(ToString::to_string));
    let (member, request) = (made.member, made.request);
    let line = line_of(device.address().storage.to_string(), made);
    let line = line.ok_or_else(|| anyhow!("the line for AzWorkspace could not be made"))?;
    out.write(line.as_bytes()).with_context(|| format!("{}", out.path().display()))?;

    let file = out.path().display().to_string();
    let mut text = format!(
        "the mail server {member} may put mails into the drive, and can read nothing there.\nThe line for AzWorkspace is in {file} \
         (readable by you only). Paste it there under the mail copy, then delete the file.\n"
    );
    match (request_is, &old_key) {
        (RequestIs::New, None) => {}
        (RequestIs::TheOneItHad, None) => text.push_str(
            "The server goes on with the mailbox that it had. Its key before this one does not count any more, so it stores nothing until \
             AzWorkspace has the new line.\n",
        ),
        (RequestIs::New | RequestIs::TheOneItHad, Some(why)) => text.push_str(&format!(
            "warning: an older key of this server still counts, because it could not be taken out: {why}. Run the command again.\n"
        )),
    }
    // The server is in and its line is safe, so an address that was not written is no error of the whole.
    let not_told = address.and_then(|address| device.tells_mail_address(&MailChange::At(address.clone())).err());
    match (address, &not_told) {
        (None, _) => {}
        (Some(address), None) => text.push_str(&found_at(address)),
        (Some(_), Some(why)) => text.push_str(&format!(
            "warning: AzMail does not find the server, because its address was not written: {why}. Run azdrive cloud mail-server --domain DOMAIN.\n"
        )),
    }
    let value = json!({
        "ok": true,
        "address": address.filter(|_| not_told.is_none()),
        "server": member.to_string(),
        "request": request.to_string(),
        "request_is_new": request_is == RequestIs::New,
        "line_file": file,
        "old_key_still_counts": old_key,
    });
    Ok((value, text))
}

/// The line for AzWorkspace.
fn line_of(storage: String, made: MailServer) -> Option<zeroize::Zeroizing<String>> {
    let MailServer {
        storage: anchors,
        account,
        member,
        key,
        space,
        request,
        seal_to,
        request_is: _,
        old_key_counts: _,
    } = made;
    let setup = SetUp {
        storage,
        drop: Dropped {
            place: Place { anchors, space, request },
            key: seal_to,
        },
        account,
        member,
        key: ServerKey { account, member, key }.digits(),
    };
    setup.to_line()
}

#[cfg(test)]
#[path = "mail_server_test.rs"]
mod tests;

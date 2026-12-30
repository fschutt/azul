//! `azproxy connect`: tie a proxy to a place. The place file says which object of which drive; for a
//! drive link, the owner's computer reads the link and its credentials and sends them with the place, so the
//! server needs nothing but what it is sent. The credentials are copied at the moment of connecting: a
//! credential that ends (a 12-hour key) is refreshed by connecting again.
//!
//! Without `--proxy` the files are written into a state folder on this computer (`--root DIR`): that is
//! `connect` on the server itself, run as the user the proxy runs as.

use std::path::{Path, PathBuf};

use azdrive_cli::{
    link::{Creds, MAX_CREDENTIALS_BYTES},
    tools::{
        exit::Failure,
        perm::{self, OpenFile},
        session,
    },
};
use azlin_sdt::text::hex;
use zeroize::Zeroizing;

use crate::{
    place::{Place, Source},
    store::Store,
    strict::MAX_BYTES,
    unit::Instance,
};

/// What `connect` sends.
pub struct Bundle {
    /// The place as the server reads it (a link points at `drive.json` in its state folder).
    pub place: Place,
    /// `drive.json` with the credentials in it; a secret.
    pub drive_json: Option<Zeroizing<String>>,
    /// The identity of the bucket a drive link names (`azlin_sdt::proxy::bucket_drive`). The identity of a folder of the
    /// server is made where the login of the proxy is known ([`remote_connect::connect_remote`]).
    pub drive: Option<String>,
}

/// The raw credentials a link names, from the link or from the credentials file.
fn raw_credentials(link: &azdrive_cli::link::DriveLink, link_path: &Path) -> Result<Creds, Failure> {
    match &link.credentials_file {
        Some(file) => {
            let file = OpenFile::open(Path::new(file))?;
            file.check_private("it holds the credentials")?;
            let bytes = file.read(MAX_CREDENTIALS_BYTES as u64)?;
            serde_json::from_slice(&bytes).map_err(|_| session::link_failure("link-bad:credentials", link_path))
        }
        None => link.credentials.clone().ok_or_else(|| session::link_failure("link-bad:credentials", link_path)),
    }
}

/// The text of `drive.json` for the server: the link with the credentials inline.
///
/// # Errors
///
/// The failures of reading the link and its credentials, and (77) credentials that have ended.
pub fn link_json(link_path: &Path, now: u64) -> Result<Zeroizing<String>, Failure> {
    let link = session::read_open_link(&OpenFile::open(link_path)?)?;
    session::credentials(&link, link_path, now)?;
    let creds = raw_credentials(&link, link_path)?;
    let mut credentials = serde_json::json!({ "access_key_id": creds.access_key_id, "secret_access_key": creds.secret_access_key });
    if let Some(token) = creds.session_token.as_ref().filter(|token| !token.is_empty()) {
        credentials["session_token"] = serde_json::json!(token);
    }
    if let Some(expire) = creds.expire.or(link.credentials_expire) {
        credentials["expire"] = serde_json::json!(expire);
    }
    let json = serde_json::json!({
        "version": 1,
        "drive": link.drive,
        "endpoint": link.endpoint,
        "region": link.region,
        "bucket": link.bucket,
        "path_style": link.path_style,
        "credentials": credentials,
    });
    Ok(Zeroizing::new(json.to_string()))
}

/// Reads the place file and, for a drive link, the link.
///
/// # Errors
///
/// A failure (2) for a file that is not there, (78) for a place or a link that is not usable, (77) for
/// credentials that have ended.
pub fn prepare(place_file: &Path, server_drive_file: &Path, now: u64, publisher: Option<[u8; 32]>) -> Result<Bundle, Failure> {
    let bytes = perm::read_capped(place_file, MAX_BYTES as u64)?;
    let text = String::from_utf8(bytes).map_err(|_| Failure::config("file-line", format!("{} is not text", place_file.display())))?;
    let mut place = Place::parse(&text)?;
    if publisher.is_some() {
        place.publisher = publisher;
    }
    let (drive_json, drive) = match &place.source {
        Source::Link(path) => {
            let json = link_json(path, now)?;
            let link = session::read_open_link(&OpenFile::open(path)?)?;
            let drive = azlin_sdt::proxy::bucket_drive(&link.endpoint, &link.bucket);
            place.source = Source::Link(server_drive_file.to_path_buf());
            (Some(json), Some(drive))
        }
        Source::Folder(_) | Source::Url(_) => (None, None),
    };
    Ok(Bundle { place, drive_json, drive })
}

/// The bundle for a public link: a place that follows it, pinned to the key in the link.
///
/// # Errors
///
/// A usage failure (64) with the sentence that says what is wrong with the link.
pub fn link_bundle(text: &str) -> Result<Bundle, Failure> {
    let (link, publisher) = crate::link::parse_pinned(text).map_err(|why| Failure::usage(format!("follow: {why}")))?;
    Ok(Bundle { place: Place { source: Source::Url(link), object: String::new(), publisher: Some(publisher) }, drive_json: None, drive: None })
}

/// Writes the files into the state folder of a proxy on this computer.
///
/// # Errors
///
/// An IO failure (74).
pub fn connect_local(store: &Store, bundle: &Bundle) -> Result<(), Failure> {
    store.ensure()?;
    if let Some(json) = &bundle.drive_json {
        perm::write_file(&store.drive_file(), json.as_bytes(), 0o600, true)?;
    }
    perm::write_file(&store.place_file(), bundle.place.to_text().as_bytes(), 0o600, true)?;
    // The next look is a first look: what was seen and said before belongs to the old place.
    for stale in [store.seen_file(), store.status_file()] {
        let _ = std::fs::remove_file(stale);
    }
    Ok(())
}

/// The pinned publisher for `--publisher HEX`.
///
/// # Errors
///
/// A usage failure (64) for an id that is not 64 hexadecimal digits.
pub fn parse_publisher(text: &str) -> Result<[u8; 32], Failure> {
    azlin_sdt::text::unhex::<32>(text).ok_or_else(|| Failure::usage("--publisher is the id of a publisher: 64 lower-case hexadecimal digits"))
}

/// The line the owner reads after connecting.
#[must_use]
pub fn summary(place: &Place) -> String {
    let pinned = place.publisher.map_or_else(String::new, |key| format!(", publisher {}", hex(&key)));
    match &place.source {
        Source::Url(link) => format!("{} (a public link){pinned}", link.endpoint()),
        Source::Link(_) => format!("{} on a drive link{pinned}", place.object),
        Source::Folder(_) => format!("{} on a folder{pinned}", place.object),
    }
}

/// Where the drive file of the site `site` is on a proxy that was installed by `install` as the instance `instance`: a place
/// file of a drive link points there.
///
/// # Errors
///
/// A usage failure (64) for no site (the place file is written here, so the site must be known) and for a name that is
/// no host name.
pub fn server_drive_file(instance: &Instance, site: Option<&str>) -> Result<PathBuf, Failure> {
    let host = site.ok_or_else(|| Failure::usage("connect: with --proxy, name the site: --site HOST (the place file points at a file in the folder of the site)"))?;
    if !crate::store::valid_site_name(host) {
        return Err(Failure::usage(format!("{host:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)")));
    }
    // The script puts the folder of the network in the place of `now` ([`remote_connect::ROOM_IN_PLACE`]).
    Ok(PathBuf::from(format!("{}/now/sites/{host}/drive.json", instance.root())))
}

#[cfg(feature = "install")]
pub use remote_connect::connect_remote;

#[cfg(feature = "install")]
pub(crate) mod remote_connect {
    use std::io::Write;

    use azdrive_cli::tools::exit::{self, Failure};
    use azul_crypto::Rng;
    use azworkspace_core::ssh::{SshTransport, Target};

    use super::{summary, Bundle};
    use crate::{
        home::{split_login, Home},
        random::hex_token,
        remote::{pick, picked_site, site_fragment, trust_host, Remote, FILE_FUNCTIONS, SCRIPT_SECONDS},
        unit::{Instance, Mode},
    };

    /// For a service of the user: the place names the drive file under `$HOME` (the folder of the proxy is in the home of the user),
    /// and the proxy reads it as a path, so the script writes the home into it. `&`, `|` and `\\` of the home are escaped for sed.
    pub(crate) static HOME_IN_PLACE: &str = r#"H=$(printf '%s' "$HOME" | sed 's/[\\&|]/\\&/g')
sed "s|\$HOME/|$H/|g" "$TMP/place" > "$TMP/place.home"
mv -f "$TMP/place.home" "$TMP/place"
"#;

    /// The place names the file of the drive in the folder of the network that the server is in now. The proxy reads it as a path, and a place in the folder of one
    /// network never leads into the folder of the next one.
    pub(crate) static ROOM_IN_PLACE: &str = r#"R=$(printf '%s' "$ROOM/sites/$SITE/drive.json" | sed 's/[\\&|]/\\&/g')
sed "s|^link .*/now/sites/.*|link $R|" "$TMP/place" > "$TMP/place.room"
mv -f "$TMP/place.room" "$TMP/place"
"#;

    /// The script: the files arrive in the text itself (the standard input of `sh -s`, never an
    /// argument), each inside a here-document whose end marker is a random word that is not in the text.
    ///
    /// # Errors
    ///
    /// A failure (1) when the random source does not answer, a usage failure (64) for a site that is no host name.
    pub fn connect_script(bundle: &Bundle, site: Option<&str>, instance: &Instance, rng: &mut dyn Rng) -> Result<String, Failure> {
        let (root, service, config) = (instance.root(), instance.service(), instance.config_flag());
        let chosen = site_fragment(site)?;
        let place = bundle.place.to_text();
        let marker = |payload: &str, rng: &mut dyn Rng| -> Result<String, Failure> {
            loop {
                let word = format!("AZPROXY_END_{}", hex_token(rng, 8)?.to_ascii_uppercase());
                if !payload.contains(&word) {
                    return Ok(word);
                }
            }
        };
        let mut script = format!(
            "set -eu\n{privilege}ROOT={root}\nBIN={binary}\nif [ ! -x \"$BIN\" ] || [ ! -d \"$ROOT\" ]; then echo 'AZ-ERROR=not-installed' >&2; exit 40; fi\n{chosen}{FILE_FUNCTIONS}TMP=$(mktemp -d)\ntrap 'rm -rf \"$TMP\"' EXIT\nchmod 0700 \"$TMP\"\naz_dir \"$ROOM/sites\" \"$ROOM/sites/$SITE\" \"$ROOM/sites/$SITE/state\"\n",
            privilege = instance.privilege(),
            binary = instance.binary(),
        );
        let word = marker(&place, rng)?;
        script.push_str(&format!("cat > \"$TMP/place\" <<'{word}'\n{place}{word}\n"));
        if instance.mode() == Mode::User {
            script.push_str(HOME_IN_PLACE);
        }
        if bundle.drive_json.is_some() {
            script.push_str(ROOM_IN_PLACE);
        }
        if let Some(json) = &bundle.drive_json {
            let word = marker(json, rng)?;
            script.push_str(&format!("cat > \"$TMP/drive\" <<'{word}'\n{}\n{word}\n", json.as_str()));
            script.push_str("az_put 0600 \"$ROOM/sites/$SITE/drive.json\" < \"$TMP/drive\"\n");
        }
        script.push_str(&format!(
            "az_put 0600 \"$ROOM/sites/$SITE/place.txt\" < \"$TMP/place\"\n\
             az_rm \"$ROOM/sites/$SITE/state/seen.txt\" \"$ROOM/sites/$SITE/state/status.txt\"\n\
             {systemctl} restart {service}\n\
             LINE=''\n\
             for _ in $(seq 1 30); do\n  LINE=$($AS \"$BIN\" status{config} --root \"$ROOT\" --site \"$SITE\" | sed -n 's/^state  *//p' | head -n 1) || true\n  case \"$LINE\" in 'no look yet'|'') sleep 1 ;; *) break ;; esac\ndone\n\
             echo \"AZ-STATUS=$LINE\"\n\
             echo \"AZ-NOTE=$($AS \"$BIN\" status{config} --root \"$ROOT\" --site \"$SITE\" | sed -n 's/^note  *//p' | head -n 1)\"\n\
             echo \"AZ-SITE=$SITE\"\n\
             az_stays\n\
             echo 'AZ-STATE=changed'\n",
            systemctl = instance.systemctl(),
        ));
        Ok(script)
    }

    /// Connects the proxy `name` of this computer to the bundle's place.
    ///
    /// # Errors
    ///
    /// A failure for an unknown proxy (2), a connection that does not work, a host key that is not the
    /// one that was confirmed (77), a proxy that is not installed, a first look that was refused (2) or
    /// could not reach the place (75).
    #[allow(clippy::too_many_arguments)]
    pub fn connect_remote(ssh: &dyn SshTransport, home: &Home, name: &str, site: Option<&str>, bundle: &Bundle, rng: &mut dyn Rng, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), Failure> {
        let mut record = home.record(name)?;
        let (user, host) = split_login(&record.login)?;
        let target = Target { host: host.to_string(), port: record.ssh_port, user: user.to_string(), key_path: record.key.clone(), known_hosts: home.known_hosts() };
        let remote = Remote::new(ssh, target);
        remote.validate()?;
        let say = |err: &mut dyn Write, line: String| {
            let _ = writeln!(err, "{line}");
        };
        // A site that asks its visitors to sign in is never on a server before its settings are.
        if let Some(site) = site {
            crate::visitor::owner::before_push(ssh, home, name, site, crate::clock::now(), rng, err)?;
        }
        say(err, format!("[1/3] checking the host key of {host}"));
        let mut never = |_: &azworkspace_core::ssh::HostKey| false;
        trust_host(ssh, home, host, record.ssh_port, None, &mut never)?;
        say(err, format!("[2/3] sending the place to {name} ({})", summary(&bundle.place)));
        let instance = record.server()?;
        let script = connect_script(bundle, site, &instance, rng)?;
        say(err, "[3/3] waiting for the first look at the place".to_string());
        if let Some(site) = site {
            crate::visitor::known::went_out(home, site)?;
        }
        let output = remote.run_ok(&script, SCRIPT_SECONDS, "connect")?;
        let status = pick(&output, "AZ-STATUS").unwrap_or_default();
        let note = pick(&output, "AZ-NOTE").unwrap_or_default();
        if status.starts_with("refused") {
            return Err(Failure::new(exit::REFUSED, "refused", format!("the proxy refused the file at the place: {note}")));
        }
        if status.starts_with("down") {
            return Err(Failure::new(exit::TRY_LATER, "place-down", format!("the proxy cannot use the place: {note}")));
        }
        record.object = Some(match &bundle.place.source {
            crate::place::Source::Url(link) => link.endpoint(),
            _ => bundle.place.object.clone(),
        });
        // The drive the object is in: what a program that puts the file there checks against its own drives.
        record.drive = match &bundle.place.source {
            crate::place::Source::Folder(path) => Some(azlin_sdt::proxy::folder_drive(host, &path.display().to_string())),
            crate::place::Source::Link(_) => bundle.drive.clone(),
            crate::place::Source::Url(_) => None,
        };
        record.publisher = bundle.place.publisher;
        home.save_record(&record)?;
        let served = picked_site(&output, site);
        let _ = writeln!(out, "connected {name} to {}{}", summary(&bundle.place), served.as_ref().map_or_else(String::new, |host| format!(" (site {host})")));
        let _ = writeln!(out, "status: {}{}", if status.is_empty() { "no look yet" } else { &status }, if note.is_empty() { String::new() } else { format!(" ({note})") });
        let address = served.as_ref().map_or_else(|| record.address(), |host| format!("{host}:{}", record.port));
        let _ = writeln!(out, "Next: open http://{address}/");
        Ok(())
    }
}

#[cfg(test)]
#[path = "connect_test.rs"]
mod tests;

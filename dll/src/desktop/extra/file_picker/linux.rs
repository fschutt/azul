//! The dialogs of a Linux desktop: `xdg-desktop-portal` over D-Bus.
//!
//! The desktop (GNOME, KDE, ...) draws the dialog in a process of its own and sends the answer as a signal. A name travels as a
//! string in the message, never through a shell. Each request waits on a thread of its own.
//!
//! The portal gets the name of the window that asked, so the desktop keeps the dialog in front of it.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    time::Duration,
};

use azul_layout::desktop::{
    file_picker::{PickOp, PickRequest},
    message_box::Message,
    native_dialog::{self, ColorRequest, DialogAnswer, PendingDialog, TypeFilter},
};
use zbus::{
    blocking::{connection::Builder, fdo::DBusProxy, Connection, Proxy},
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

const DESTINATION: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
/// How long the portal may take to open the dialog. The bus starts the portal first when it does not run yet.
const OPENS_WITHIN: Duration = Duration::from_secs(30);
/// How often a waiting request looks whether the portal still runs. The person may take as long as they like.
const LOOK_EVERY: Duration = Duration::from_secs(5);

static REQUESTS: AtomicU32 = AtomicU32::new(0);

type Options = HashMap<&'static str, Value<'static>>;
type Results = HashMap<String, OwnedValue>;

fn on_a_thread<T: Send + 'static>(ask: impl FnOnce() -> DialogAnswer<T> + Send + 'static) -> PendingDialog<T> {
    let (reply, pending) = native_dialog::pending();
    match std::thread::Builder::new()
        .name("azul-dialog".to_string())
        .spawn(move || reply.give(ask()))
    {
        Ok(_thread) => pending,
        Err(why) => PendingDialog::answered(DialogAnswer::Failed(format!("The dialog could not open: {why}"))),
    }
}

/// Opens the dialog for `request`. `parent` is the portal's name of the window that asked, empty for none.
pub fn pick(request: PickRequest, parent: String) -> PendingDialog<Vec<String>> {
    on_a_thread(move || {
        let method = if request.op == PickOp::Save { "SaveFile" } else { "OpenFile" };
        match ask_portal("FileChooser", method, &parent, Some(&request.title), file_options(&request)) {
            DialogAnswer::Chosen(results) => chosen_files(&results),
            DialogAnswer::Cancelled => DialogAnswer::Cancelled,
            DialogAnswer::NoDialog(why) => DialogAnswer::NoDialog(why),
            DialogAnswer::Failed(why) => DialogAnswer::Failed(why),
        }
    })
}

/// What the portal is told about a request for files, without the token.
pub(super) fn file_options(request: &PickRequest) -> Options {
    let mut options = Options::new();
    match request.op {
        PickOp::Open | PickOp::Save => {}
        PickOp::OpenMultiple => drop(options.insert("multiple", Value::from(true))),
        PickOp::OpenDirectory => drop(options.insert("directory", Value::from(true))),
    }
    let start = native_dialog::start_of(request.default_location.as_deref());
    if let Some(folder) = &start.folder {
        use std::os::unix::ffi::OsStrExt;
        let mut bytes = folder.as_os_str().as_bytes().to_vec();
        bytes.push(0); // the portal reads a C string
        options.insert("current_folder", Value::from(bytes));
    }
    if let (PickOp::Save, Some(name)) = (request.op, start.name) {
        options.insert("current_name", Value::from(name));
    }
    let filters: Vec<(String, Vec<(u32, String)>)> = request
        .filters
        .iter()
        .filter_map(|(name, patterns)| {
            let kinds: Vec<(u32, String)> = native_dialog::type_filters(patterns)
                .into_iter()
                .map(|filter| match filter {
                    TypeFilter::Ending(ending) => (0, any_case(&ending)),
                    TypeFilter::Mime(mime) => (1, mime),
                })
                .collect();
            (!kinds.is_empty()).then(|| (if name.is_empty() { "Files".to_string() } else { name.clone() }, kinds))
        })
        .collect();
    if !filters.is_empty() && request.op != PickOp::OpenDirectory {
        options.insert("filters", Value::from(filters));
    }
    options
}

/// `png` as a pattern that also finds `PHOTO.PNG`: `*.[pP][nN][gG]`. The portal compares letter by letter.
fn any_case(ending: &str) -> String {
    let letters = ending.chars().map(|c| {
        if c.is_ascii_alphabetic() {
            format!("[{}{}]", c.to_ascii_lowercase(), c.to_ascii_uppercase())
        } else {
            c.to_string()
        }
    });
    format!("*.{}", letters.collect::<String>())
}

fn chosen_files(results: &Results) -> DialogAnswer<Vec<String>> {
    let uris = results
        .get("uris")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| Vec::<String>::try_from(v).ok());
    let paths: Result<Vec<String>, String> = uris
        .unwrap_or_default()
        .iter()
        .map(|uri| native_dialog::path_of_file_uri(uri))
        .collect();
    match paths {
        Ok(paths) if paths.is_empty() => DialogAnswer::Failed("The file dialog gave no file.".to_string()),
        Ok(paths) => DialogAnswer::Chosen(paths),
        Err(why) => DialogAnswer::Failed(why),
    }
}

/// A portal has no message box, and the desktops have no other one in common.
pub fn message(_message: Message<'_>) -> DialogAnswer<()> {
    DialogAnswer::NoDialog("A Linux desktop has no message box.".to_string())
}

/// Lets the person pick a colour from the screen; that is the colour dialog of the portal.
pub fn color(_request: ColorRequest, parent: String) -> PendingDialog<[u8; 3]> {
    on_a_thread(
        move || match ask_portal("Screenshot", "PickColor", &parent, None, Options::new()) {
            DialogAnswer::Chosen(results) => {
                let color = results
                    .get("color")
                    .and_then(|v| v.try_clone().ok())
                    .and_then(|v| <(f64, f64, f64)>::try_from(v).ok());
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // between 0 and 255
                let byte = |part: f64| (part.clamp(0.0, 1.0) * 255.0).round() as u8;
                color.map_or_else(
                    || DialogAnswer::Failed("The colour dialog gave no colour.".to_string()),
                    |(r, g, b)| DialogAnswer::Chosen([byte(r), byte(g), byte(b)]),
                )
            }
            DialogAnswer::Cancelled => DialogAnswer::Cancelled,
            DialogAnswer::NoDialog(why) => DialogAnswer::NoDialog(why),
            DialogAnswer::Failed(why) => DialogAnswer::Failed(why),
        },
    )
}

fn no_portal(why: &zbus::Error) -> String {
    format!("This desktop has no file dialog. Install xdg-desktop-portal and the part for your desktop, such as xdg-desktop-portal-gtk. ({why})")
}

/// One request to the portal: the call, then the wait for its signal.
fn ask_portal(interface: &str, method: &str, parent: &str, title: Option<&str>, options: Options) -> DialogAnswer<Results> {
    let connection = match Builder::session()
        .map(|b| b.method_timeout(OPENS_WITHIN))
        .and_then(Builder::build)
    {
        Ok(connection) => connection,
        Err(why) => return DialogAnswer::NoDialog(no_portal(&why)),
    };
    let answer = ask_on(&connection, interface, method, parent, title, options);
    // ends the thread that waits for the signal, also when no signal came
    drop(connection.close());
    answer
}

fn ask_on(
    connection: &Connection,
    interface: &str,
    method: &str,
    parent: &str,
    title: Option<&str>,
    mut options: Options,
) -> DialogAnswer<Results> {
    let failed = |why: zbus::Error| DialogAnswer::Failed(format!("The dialog failed: {why}"));
    let Some(sender) = connection.unique_name().map(|n| n.trim_start_matches(':').replace('.', "_")) else {
        return DialogAnswer::Failed("The dialog failed: the bus gave this program no name.".to_string());
    };
    let token = format!("azuldialog{}", REQUESTS.fetch_add(1, Ordering::Relaxed));
    // The answer can come before the call returns. The place it comes from is known beforehand, so it is watched first.
    let place = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
    let watched = Proxy::new(connection, DESTINATION, place, "org.freedesktop.portal.Request");
    let mut signals = match watched.and_then(|request| request.receive_signal("Response")) {
        Ok(signals) => signals,
        Err(why) => return failed(why),
    };
    options.insert("handle_token", Value::from(token));

    let portal = match Proxy::new(connection, DESTINATION, PATH, format!("org.freedesktop.portal.{interface}")) {
        Ok(portal) => portal,
        Err(why) => return DialogAnswer::NoDialog(no_portal(&why)),
    };
    let called: zbus::Result<OwnedObjectPath> = match title {
        Some(title) => portal.call(method, &(parent, title, options)),
        None => portal.call(method, &(parent, options)),
    };
    if let Err(why) = called {
        return DialogAnswer::NoDialog(no_portal(&why));
    }

    let (sent, response) = mpsc::channel();
    let waiting = std::thread::Builder::new()
        .name("azul-dialog-signal".to_string())
        .spawn(move || {
            if let Some(message) = signals.next() {
                drop(sent.send(message));
            }
        });
    if let Err(why) = waiting {
        return DialogAnswer::Failed(format!("The dialog failed: {why}"));
    }
    let message = loop {
        match response.recv_timeout(LOOK_EVERY) {
            Ok(message) => break message,
            Err(mpsc::RecvTimeoutError::Timeout) if portal_runs(connection) => {}
            Err(_) => return DialogAnswer::Failed("The dialog ended without an answer.".to_string()),
        }
    };
    match message.body().deserialize::<(u32, Results)>() {
        Ok((0, results)) => DialogAnswer::Chosen(results),
        Ok((1, _)) => DialogAnswer::Cancelled,
        Ok((code, _)) => DialogAnswer::Failed(format!("The dialog ended early (code {code}).")),
        Err(why) => failed(why),
    }
}

/// Whether the portal is still on the bus. One that crashed sends no answer any more.
fn portal_runs(connection: &Connection) -> bool {
    let Ok(name) = DESTINATION.try_into() else { return false };
    DBusProxy::new(connection)
        .and_then(|bus| Ok(bus.name_has_owner(name)?))
        .unwrap_or(false)
}

#[cfg(test)]
#[path = "linux_test.rs"]
mod linux_test;

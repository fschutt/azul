//! A box with a sentence and one or two buttons, which waits for the person.
//!
//! A Mac shows it through `CoreFoundation` and Windows through `MessageBoxW`, both inside this process and from any thread, also while the
//! app is ending after a panic. Linux has no such call. There the box is `kdialog` or `zenity`, started with the texts as arguments
//! of their own; without either the answer is [`DialogAnswer::NoDialog`], and the caller writes the sentence to stderr.

use super::{dialogs::MsgBoxIcon, native_dialog::DialogAnswer};

/// The buttons of a box. The first is the one that agrees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Buttons {
    Ok,
    OkCancel,
    YesNo,
}

/// What a box shows.
#[derive(Debug, Clone, Copy)]
pub struct Message<'a> {
    pub title: &'a str,
    pub text: &'a str,
    pub icon: MsgBoxIcon,
    pub buttons: Buttons,
}

/// Shows the box and waits. `Chosen` is OK or Yes, `Cancelled` is Cancel or No.
pub fn show(message: Message<'_>) -> DialogAnswer<()> {
    platform::show(message)
}

#[cfg(target_os = "macos")]
mod platform {
    use core::ffi::c_void;

    use super::{Buttons, DialogAnswer, Message, MsgBoxIcon};

    type Ref = *const c_void;
    const UTF8: u32 = 0x0800_0100;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithBytes(allocator: Ref, bytes: *const u8, len: isize, encoding: u32, external: u8) -> Ref;
        fn CFRelease(object: Ref);
        fn CFUserNotificationDisplayAlert(
            timeout: f64,
            flags: usize,
            icon: Ref,
            sound: Ref,
            localization: Ref,
            header: Ref,
            message: Ref,
            default_button: Ref,
            alternate_button: Ref,
            other_button: Ref,
            response: *mut usize,
        ) -> i32;
    }

    /// A string of `CoreFoundation`, released at the end. Null for no text, which the alert takes as "leave it out".
    struct Text(Ref);

    impl Text {
        fn new(text: Option<&str>) -> Self {
            Self(text.map_or(core::ptr::null(), |text| {
                // SAFETY: the pointer and the length are those of `text`, which the call copies.
                unsafe { CFStringCreateWithBytes(core::ptr::null(), text.as_ptr(), text.len().cast_signed(), UTF8, 0) }
            }))
        }
    }

    impl Drop for Text {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: made by `CFStringCreateWithBytes`, and released once.
                unsafe { CFRelease(self.0) };
            }
        }
    }

    pub(super) fn show(message: Message<'_>) -> DialogAnswer<()> {
        let level = match message.icon {
            MsgBoxIcon::Error => 0,
            MsgBoxIcon::Info | MsgBoxIcon::Question => 1,
            MsgBoxIcon::Warning => 2,
        };
        let (agree, refuse) = match message.buttons {
            Buttons::Ok => ("OK", None),
            Buttons::OkCancel => ("OK", Some("Cancel")),
            Buttons::YesNo => ("Yes", Some("No")),
        };
        let texts = [Some(message.title), Some(message.text), Some(agree), refuse].map(Text::new);
        let [title, text, agree, refuse] = &texts;
        let mut response = 0_usize;
        let null: Ref = core::ptr::null();
        // SAFETY: every string is null or lives until the end of this function; `response` is written before the call returns.
        let failed = unsafe {
            CFUserNotificationDisplayAlert(
                0.0, level, null, null, null, title.0, text.0, agree.0, refuse.0, null, &raw mut response,
            )
        };
        if failed != 0 {
            return DialogAnswer::NoDialog(format!("The system could not show a message (code {failed})."));
        }
        // the two lowest bits name the button; 0 is the one that agrees
        if response & 3 == 0 { DialogAnswer::Chosen(()) } else { DialogAnswer::Cancelled }
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use core::ffi::c_void;

    use super::{Buttons, DialogAnswer, Message, MsgBoxIcon};

    const IDOK: i32 = 1;
    const IDYES: i32 = 6;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(owner: *mut c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().filter(|c| *c != 0).chain(Some(0)).collect()
    }

    pub(super) fn show(message: Message<'_>) -> DialogAnswer<()> {
        let icon = match message.icon {
            MsgBoxIcon::Error => 0x10,
            MsgBoxIcon::Question => 0x20,
            MsgBoxIcon::Warning => 0x30,
            MsgBoxIcon::Info => 0x40,
        };
        let buttons = match message.buttons {
            Buttons::Ok => 0,
            Buttons::OkCancel => 1,
            Buttons::YesNo => 4,
        };
        let set_foreground = 0x1_0000;
        let (text, title) = (wide(message.text), wide(message.title));
        // SAFETY: both strings end with a zero and live until the call returns; the box has no owner.
        let pressed = unsafe {
            MessageBoxW(core::ptr::null_mut(), text.as_ptr(), title.as_ptr(), icon | buttons | set_foreground)
        };
        match pressed {
            0 => DialogAnswer::NoDialog("The system could not show a message.".to_string()),
            IDOK | IDYES => DialogAnswer::Chosen(()),
            _ => DialogAnswer::Cancelled,
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod platform {
    use std::{
        path::{Path, PathBuf},
        process::{Command, Stdio},
    };

    use super::{linux_arguments, DialogAnswer, LinuxBox, Message};

    /// The first of the two programs in the folders of `PATH`, the one of the running desktop first.
    fn find() -> Option<(LinuxBox, PathBuf)> {
        let kde = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_ascii_uppercase().contains("KDE"));
        let order = if kde { [LinuxBox::Kdialog, LinuxBox::Zenity] } else { [LinuxBox::Zenity, LinuxBox::Kdialog] };
        let path = std::env::var_os("PATH")?;
        let folders: Vec<PathBuf> = std::env::split_paths(&path).filter(|p: &PathBuf| p.is_absolute()).collect();
        order.into_iter().find_map(|kind| {
            folders.iter().map(|f| f.join(kind.program())).find(|p: &PathBuf| Path::is_file(p)).map(|p| (kind, p))
        })
    }

    /// No time limit: the box waits for a person. Its streams are closed, so it cannot stop at a full pipe or read the terminal.
    pub(super) fn show(message: Message<'_>) -> DialogAnswer<()> {
        let Some((kind, program)) = find() else {
            return DialogAnswer::NoDialog("This computer has no program for messages (zenity or kdialog).".to_string());
        };
        let ended = Command::new(&program)
            .args(linux_arguments(kind, message))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        match ended.map(|status| status.code()) {
            Ok(Some(0)) => DialogAnswer::Chosen(()),
            Ok(Some(1)) => DialogAnswer::Cancelled,
            Ok(_) => DialogAnswer::Failed(format!("{} ended early.", program.display())),
            Err(why) => DialogAnswer::NoDialog(format!("{} did not start: {why}", program.display())),
        }
    }
}

/// The two programs of Linux that show a message.
#[cfg(any(test, not(any(target_os = "macos", target_os = "windows"))))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LinuxBox {
    Zenity,
    Kdialog,
}

#[cfg(any(test, not(any(target_os = "macos", target_os = "windows"))))]
impl LinuxBox {
    const fn program(self) -> &'static str {
        match self {
            Self::Zenity => "zenity",
            Self::Kdialog => "kdialog",
        }
    }
}

/// The arguments for a box. Each text is one argument, joined to its option with `=` where the program allows it: a text that begins
/// with `--` is then a text and not an option.
#[cfg(any(test, not(any(target_os = "macos", target_os = "windows"))))]
pub(super) fn linux_arguments(kind: LinuxBox, message: Message<'_>) -> Vec<String> {
    let title = format!("--title={}", message.title);
    match kind {
        LinuxBox::Zenity => {
            let mode = match (message.buttons, message.icon) {
                (Buttons::OkCancel | Buttons::YesNo, _) => "--question",
                (Buttons::Ok, MsgBoxIcon::Error) => "--error",
                (Buttons::Ok, MsgBoxIcon::Warning) => "--warning",
                (Buttons::Ok, MsgBoxIcon::Info | MsgBoxIcon::Question) => "--info",
            };
            // `--no-markup` shows `<` and `&` as they are; zenity still reads `\n` in a text as a new line
            let text = format!("--text={}", message.text.replace('\\', "\\\\"));
            let mut arguments = vec![mode.to_string(), "--no-markup".to_string(), title, text];
            if message.buttons == Buttons::OkCancel {
                arguments.extend(["--ok-label=OK".to_string(), "--cancel-label=Cancel".to_string()]);
            }
            arguments
        }
        LinuxBox::Kdialog => {
            let mode = match (message.buttons, message.icon) {
                (Buttons::OkCancel, _) => "--warningcontinuecancel",
                (Buttons::YesNo, _) => "--yesno",
                (Buttons::Ok, MsgBoxIcon::Error) => "--error",
                (Buttons::Ok, MsgBoxIcon::Warning) => "--sorry",
                (Buttons::Ok, MsgBoxIcon::Info | MsgBoxIcon::Question) => "--msgbox",
            };
            vec![title, mode.to_string(), message.text.to_string()]
        }
    }
}

#[cfg(test)]
#[path = "message_box_test.rs"]
mod message_box_test;

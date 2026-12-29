//! Microsoft Defender can stop a program of a job: it takes the file away or ends the process, and the step then fails with an error that names neither.
//! Defender writes each case into the event log of Windows, and azci reads it there and says it, for example
//! `Defender stopped work\build.exe (Trojan:Win32/Bearfoos.A!ml)`. azci only reads: it changes no setting of Defender.

use std::path::Path;

/// One file or process that Defender stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stopped {
    /// Below the folder that was asked for, such as `work\build.exe`.
    pub file: String,
    /// The name that Defender has for it.
    pub threat: String,
}

/// A name is chosen by the program that wrote the file, so it is cut and shown without signs that move the cursor of a terminal.
const LONGEST: usize = 200;

fn shown(text: &str) -> String {
    text.chars().map(|sign| if sign.is_control() { '?' } else { sign }).take(LONGEST).collect()
}

/// The text of one field of an event: `<Data Name='Threat Name'>...</Data>`.
fn field(event: &str, name: &str) -> Option<String> {
    let begin = format!("<Data Name='{name}'>");
    let rest = &event[event.find(&begin)? + begin.len()..];
    let text = &rest[..rest.find("</Data>")?];
    // `&amp;` last, or `&amp;lt;` would become `<`
    Some(text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&"))
}

/// What an event says about files below `folder`. Its field `Path` is a list such as
/// `file:_C:\jobs\x\work\a.exe; behavior:_process: C:\jobs\x\work\b.exe, pid:1176:33`.
pub fn read(event: &str, folder: &str) -> Vec<Stopped> {
    let (Some(threat), Some(paths)) = (field(event, "Threat Name"), field(event, "Path")) else { return Vec::new() };
    let folder = format!("{}\\", folder.trim_end_matches('\\')).to_lowercase();
    let mut all: Vec<Stopped> = Vec::new();
    for part in paths.split("; ") {
        let part = part.split_once(":_").map_or(part, |(_, rest)| rest);
        let path = part.strip_prefix("process: ").map_or(part, |process| process.split(", pid:").next().unwrap_or(process));
        // Windows does not tell capital letters apart in a path; the length can only change with letters that a path of azci does not have
        let below = path.get(..folder.len()).filter(|start| start.to_lowercase() == folder).and_then(|_| path.get(folder.len()..));
        if let Some(below) = below {
            let one = Stopped { file: shown(below), threat: shown(&threat) };
            if !all.contains(&one) {
                all.push(one);
            }
        }
    }
    all
}

/// One sentence for all of them, and at most three names.
pub fn sentence(all: &[Stopped]) -> Option<String> {
    let mut said: Vec<String> = all.iter().take(3).map(|one| format!("{} ({})", one.file, one.threat)).collect();
    if said.is_empty() {
        return None;
    }
    if all.len() > 3 {
        said.push(format!("{} more", all.len() - 3));
    }
    Some(format!("Defender stopped {}", said.join(", ")))
}

/// Where a step failed.
#[derive(Clone, Copy, Debug)]
pub enum At<'a> {
    /// In the folder of a job. Its files have names that the person knows, such as `work\build.exe`.
    Job(&'a Path),
    /// In the folder for files that come from another machine. They have no names of their own there.
    Arrival(&'a Path),
}

/// What Windows says when a virus scanner holds a file back, at the end of the text of an error: `ERROR_VIRUS_INFECTED` and `ERROR_VIRUS_DELETED`.
fn held_back(why: &str) -> bool {
    why.contains("(os error 225)") || why.contains("(os error 226)")
}

/// The time from which on events count for a step.
#[derive(Clone, Copy, Debug)]
pub struct Since(std::time::Instant);

impl Since {
    pub fn now() -> Since {
        Since(std::time::Instant::now())
    }

    /// What Defender stopped there since then, as a sentence. When the event log cannot be read, that is said in the log of azci, and the step keeps the
    /// error that it has.
    pub fn said(self, at: At<'_>) -> Option<String> {
        // a second more, since the event log has a clock of its own
        let ms = u64::try_from(self.0.elapsed().as_millis()).unwrap_or(u64::MAX).saturating_add(1000);
        let events = match events(ms) {
            Ok(events) => events,
            Err(why) => {
                eprintln!("AzCI: whether Defender stopped something is not known: {why}");
                return None;
            }
        };
        let (At::Job(folder) | At::Arrival(folder)) = at;
        let folder = folder.display().to_string();
        let folder = folder.strip_prefix(r"\\?\").unwrap_or(&folder);
        let mut all: Vec<Stopped> = Vec::new();
        for mut one in events.iter().flat_map(|event| read(event, folder)) {
            match at {
                At::Job(_) => {}
                At::Arrival(_) => one.file = "a file that came from the other machine".to_string(),
            }
            if !all.contains(&one) {
                all.push(one);
            }
        }
        sentence(&all)
    }

    /// The reason of a step that failed: what Defender did when it was Defender, and else `why`. Windows gives the error a moment before Defender has
    /// written down the name of the threat, so this waits up to [`FOR_THE_NAME`] for it.
    pub fn instead_of(self, why: String, at: At<'_>) -> String {
        let began = std::time::Instant::now();
        loop {
            if let Some(said) = self.said(at) {
                return said;
            }
            if !held_back(&why) {
                return why;
            }
            if began.elapsed() > FOR_THE_NAME {
                return format!("the virus scanner of this machine stopped a file: {why}");
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    }
}

/// How long [`Since::instead_of`] waits.
const FOR_THE_NAME: std::time::Duration = std::time::Duration::from_secs(5);

/// Defender is a part of Windows.
#[cfg(not(windows))]
fn events(_ms: u64) -> Result<Vec<String>, String> {
    Ok(Vec::new())
}

/// The events in which Defender found (1116) or removed (1117) something in the last `ms` milliseconds, the newest first.
#[cfg(windows)]
fn events(ms: u64) -> Result<Vec<String>, String> {
    use windows_sys::Win32::{
        Foundation::{GetLastError, ERROR_EVT_CHANNEL_NOT_FOUND, ERROR_NO_MORE_ITEMS},
        System::EventLog::{EvtClose, EvtNext, EvtQuery, EvtQueryChannelPath, EvtQueryReverseDirection, EvtRender, EvtRenderEventXml, EVT_HANDLE},
    };

    use crate::exe_jail_windows::{failed, wide};

    struct Open(EVT_HANDLE);
    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: a call below gave it out, and this is the only place that gives it back.
            unsafe { EvtClose(self.0) };
        }
    }
    const MOST: usize = 64;
    const LONGEST_EVENT: usize = 64 * 1024;

    let log = wide("Microsoft-Windows-Windows Defender/Operational");
    let ask = wide(&format!("*[System[(EventID=1116 or EventID=1117) and TimeCreated[timediff(@SystemTime) <= {ms}]]]"));
    // SAFETY: both texts end with a zero, and 0 stands for this machine.
    let found = unsafe { EvtQuery(0, log.as_ptr(), ask.as_ptr(), EvtQueryChannelPath | EvtQueryReverseDirection) };
    if found == 0 {
        // a Windows Server from which Defender was removed has no such log
        // SAFETY: the call has no arguments.
        return if unsafe { GetLastError() } == ERROR_EVT_CHANNEL_NOT_FOUND { Ok(Vec::new()) } else { Err(failed("the event log of Defender")) };
    }
    let found = Open(found);
    let mut all = Vec::new();
    while all.len() < MOST {
        let (mut one, mut count) = (0, 0);
        // SAFETY: there is room for one event, as the call is told, and the pointers are to local values.
        if unsafe { EvtNext(found.0, 1, &raw mut one, 2000, 0, &raw mut count) } == 0 {
            // SAFETY: the call has no arguments.
            return if unsafe { GetLastError() } == ERROR_NO_MORE_ITEMS { Ok(all) } else { Err(failed("the next event of Defender")) };
        }
        let one = Open(one);
        let (mut room, mut used, mut fields) = (vec![0u16; LONGEST_EVENT / 2], 0, 0);
        // SAFETY: the room is as large as it is said to be, in bytes, and the pointers are to local values.
        if unsafe { EvtRender(0, one.0, EvtRenderEventXml, LONGEST_EVENT as u32, room.as_mut_ptr().cast(), &raw mut used, &raw mut fields) } == 0 {
            return Err(failed("an event of Defender"));
        }
        room.truncate(used as usize / 2);
        all.push(String::from_utf16_lossy(&room).trim_end_matches('\0').to_string());
    }
    Ok(all)
}

#[cfg(test)]
#[path = "defender_test.rs"]
mod tests;

//! Whether a person is signed in at this machine.
//!
//! A program with `--ability dotnet` may use COM, and two helpers of Windows (both called RuntimeBroker) let every container with COM start them. They run
//! as the person at the screen. So such a program runs only while no person is signed in, at the screen or over Remote Desktop, and it ends when somebody
//! signs in. A sign-in over ssh has no screen and does not count: the helpers do not start then.

use std::ptr;

use windows_sys::Win32::System::RemoteDesktop::{
    WTSConnectQuery, WTSConnected, WTSDown, WTSEnumerateSessionsW, WTSFreeMemory, WTSIdle, WTSInit, WTSListen, WTSReset, WTS_CONNECTSTATE_CLASS, WTS_SESSION_INFOW,
};

use crate::exe_jail_windows::failed;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Screen {
    /// Every screen shows the page for the sign-in.
    Free,
    /// Somebody is signed in, also when the connection of Remote Desktop is cut.
    Person,
}

/// What Windows says of one session. Session 0 has the services of the machine. A state that is not in this list counts as a person.
#[allow(non_upper_case_globals)]
fn of(session: u32, state: WTS_CONNECTSTATE_CLASS) -> Screen {
    match (session, state) {
        (0, _) | (_, WTSConnected | WTSConnectQuery | WTSIdle | WTSListen | WTSReset | WTSDown | WTSInit) => Screen::Free,
        (_, _) => Screen::Person,
    }
}

pub fn now() -> Result<Screen, String> {
    let (mut first, mut count): (*mut WTS_SESSION_INFOW, u32) = (ptr::null_mut(), 0);
    // SAFETY: null stands for this machine, and the pointers are to local values.
    if unsafe { WTSEnumerateSessionsW(ptr::null_mut(), 0, 1, &raw mut first, &raw mut count) } == 0 {
        return Err(failed("who is signed in at this machine"));
    }
    // SAFETY: Windows wrote `count` structs there, and they are read before the memory goes back.
    let person = unsafe { std::slice::from_raw_parts(first, count as usize) }.iter().any(|one| of(one.SessionId, one.State) == Screen::Person);
    // SAFETY: the call above gave it out.
    unsafe { WTSFreeMemory(first.cast()) };
    Ok(if person { Screen::Person } else { Screen::Free })
}

#[cfg(test)]
#[path = "exe_screen_windows_test.rs"]
mod tests;

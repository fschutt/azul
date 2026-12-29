use windows_sys::Win32::System::RemoteDesktop::{WTSActive, WTSDisconnected, WTSShadow};

use super::*;

#[test]
fn a_cut_remote_desktop_is_still_a_person() {
    // what `qwinsta` shows on a server where the screen waits for a sign-in
    assert_eq!((of(0, WTSDisconnected), of(1, WTSConnected)), (Screen::Free, Screen::Free));
    for state in [WTSActive, WTSDisconnected, WTSShadow, 99] {
        assert_eq!(of(2, state), Screen::Person, "{state}");
    }
}

#[test]
fn windows_answers() {
    assert!(now().is_ok());
}

---
slug: system/secrets
title: Secrets and Biometrics
language: en
canonical_slug: system/secrets
audience: external
maturity: beta
guide_order: 126
topic_only: false
short_desc: Keep a secret in the system keyring behind the user's fingerprint, face or passcode - one model on macOS, iOS, Android, Windows and Linux - and ask for permissions only when needed
prerequisites: [events, events/callbacks]
tracked_files:
  - core/src/keyring.rs
  - core/src/biometric.rs
  - layout/src/managers/keyring.rs
  - layout/src/managers/biometric.rs
  - layout/src/managers/permission.rs
  - layout/src/managers/stand_in_user.rs
  - dll/src/desktop/extra/keyring/mod.rs
last_generated_rev: 754b7f00e088960c14db598f64fa200dacc28bf1
generated_at: 2026-11-28T00:00:00Z
default-search-keys:
  - keyring_store
  - keyring_store_protected
  - keyring_unlock
  - KeyringProtection
  - KeyringResult
  - KeyringSupport
  - needs_prompt
  - request_biometric_auth
  - open_app_settings
---

# Secrets and Biometrics

## Introduction

A secret - a vault key, a token - goes into the platform's own credential store, never
into your files. How strongly it is guarded is a choice you make when you store it, and
the same choice means the same on every platform:

| `KeyringProtection` | Who may read it | Shows a sheet |
|---|---|---|
| `DeviceUnlocked` | the app, while the user's session is unlocked | never |
| `UserPresence` | the app, after the user proved presence via biometric, PIN, or passcode | on every read |
| `Biometric` | the app, after a biometric match (no passcode fallback; invalidated if biometrics change) | on every read |

Rules enforced across platforms:

1. OS prompts only appear for `keyring_unlock` and `keyring_store_protected`, invoked from a user-input callback with a prompt message. `keyring_get` and quiet/background calls return `WouldPrompt` for protected items without prompting.
2. `Denied` indicates the OS denied access.
3. Items never downgrade protection: unsupported devices return `NotEnrolled` or `Unavailable` without storing data.
4. `Keyring::needs_prompt` checks protection metadata without showing a prompt so apps can distinguish invalidated, prompt-protected, and absent keys.

## What guards the secret, per platform

`Keyring::support(level)` queries device capability at runtime:

| Platform | `UserPresence` | `Biometric` | Enforced by |
|---|---|---|---|
| iOS | `SecAccessControl` userPresence with `LAContext` | `biometryCurrentSet` | **Hardware**: Secure Enclave enforces access control before releasing key material. |
| Signed macOS | Data-protection keychain access control | `biometryCurrentSet` (Touch ID) | **Hardware**: Secure Enclave / keychain access control. |
| Unsigned macOS | `Unavailable` | `Unavailable` | Legacy keychain lacks access-control items. |
| Android 9+ | Keystore key gated by `BiometricPrompt` + `CryptoObject` (API 30+: biometric or credential) | Biometric only (`setInvalidatedByBiometricEnrollment`, StrongBox when present) | **Hardware**: TEE or StrongBox releases key material after authentication. |
| Windows 10+ | Windows Hello key entropy | `Unavailable` (Hello does not distinguish PIN from biometrics) | **Library**: TPM-backed Hello signature gates retrieval. |
| Linux | Desktop polkit dialog (`io.azul.keyring.unlock` via `/usr/share/polkit-1/actions/io.azul.keyring.policy`; otherwise `NotEnrolled`) | `fprintd` fingerprint verification | **Library**: Azul authenticates the user, then reads from Secret Service. |

`Hardware` means key material cannot be read without passing OS/secure-enclave verification. `Library` means Azul checks authentication before reading the stored secret; standalone `request_biometric_auth` is also a boolean confirmation gate and does not unlock key material.

## The flow

```rust,ignore
// Turning on "unlock with this device" (a button's callback):
match Keyring::support(KeyringProtection::Biometric) {
    KeyringSupport::Hardware | KeyringSupport::Library => {
        info.keyring_store_protected(
            "vault-key".into(),
            vault_key,
            KeyringProtection::Biometric,
            KeyringPrompt::create("Turn on unlocking with this device".into()),
        );
    }
    KeyringSupport::NotEnrolled => { /* "set up a fingerprint or face first" */ }
    KeyringSupport::Unavailable => { /* offer the password only */ }
}

// Before the sheet: say what is about to happen (no sheet shows for this question).
match Keyring::needs_prompt("vault-key".into()) {
    KeyringNeed::Biometric => { /* "Touch ID or Face ID will ask" */ }
    KeyringNeed::UserPresence => { /* "your fingerprint or passcode will ask" */ }
    KeyringNeed::Invalidated => { /* the fingers changed: ask for the password, store the key again */ }
    _ => { /* nothing to explain */ }
}

// Unlocking (the unlock button's callback). The sheet comes now, with this text:
info.keyring_unlock(
    "vault-key".into(),
    KeyringPrompt::create("Unlock your vault".into()),
);

// The answer arrives at a later callback of the KeyringResult event:
match info.get_keyring_result().into_option() {
    Some(KeyringResult::Retrieved(key)) => { /* open the vault */ }
    Some(KeyringResult::Cancelled | KeyringResult::Failed) => { /* offer the password */ }
    Some(KeyringResult::LockedOut) => { /* biometrics are locked: the password */ }
    Some(KeyringResult::Invalidated) => { /* the fingers changed: store the key again */ }
    Some(KeyringResult::NotEnrolled) => { /* nothing is enrolled any more */ }
    Some(KeyringResult::WouldPrompt) => { /* you called keyring_get on a protected item */ }
    _ => { /* NotFound, Denied, Unavailable, Error */ }
}
```

Background work reads without ever asking: `Keyring::get_quietly_in` answers `WouldPrompt` where
a sheet or the system's own dialog would have been needed, and the app waits for the user's own
action.

## Permissions

A permission dialog comes **only when the user triggered a feature that needs it**.

- `get_permission_status` never prompts: it reads the manager, which folds in the platform's
  quiet read at most once a second, with every pass of the event loop (a click, a key, the window
  coming back from the system's settings), so a switch the user flipped there shows up.
- A request goes out only after a user gesture (a click, a tap, a key press), one capability
  per gesture - a probe node in the first DOM never asks at launch.
- A denied permission is remembered and **not asked again**. Tell the user and offer
  `open_app_settings(capability)`, which opens the system's settings page for it and answers
  `Opened` or `Unsupported` (Linux has no such page).
- iOS and macOS ask for the Local Network permission when the first local-network announcement
  goes out; `IrohConfig::create` therefore leaves local discovery off, and an app turns it on
  with `with_local_discovery(true)` when the user starts pairing or a call.

## Testing

A test or headless run never reaches the system keyring or a sensor: the stand-in keyring has the
same semantics and a scripted user - what is enrolled, and what they do at each sheet (a match, a
mismatch, a cancel, a lockout, the passcode, a change of the enrolled fingers) - so the flows
above run the same on every host, a phone included.

## Moving from the first version

Unprotected items use `keyring_store(key, secret)` (and `Keyring::store_blocking`, `store_blocking_in`, `store_quietly_in`). Prompted items use `keyring_store_protected(key, secret, KeyringProtection::..., prompt)` and `keyring_unlock(key, prompt)`. Plain `keyring_get` or quiet reads on protected entries return `KeyringResult::WouldPrompt`, keeping `Denied` reserved for OS denial. Match arms cover all `KeyringResult` (`Cancelled`, `Failed`, `LockedOut`, `NotEnrolled`, `Invalidated`, `WouldPrompt`) and `BiometricResult` (`LockedOut`, `NotEnrolled`) outcomes.

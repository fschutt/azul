//! Where an Azlin app's trust comes from. This is the one file that says which keys a build
//! believes: they are CONSTANTS compiled into it, and a shipped build reads nothing else.
//!
//! The update chain used to end in a string from the shared config (`~/.azlin/config.json`, or
//! whatever `$AZLIN_CONFIG` named) - the lowest layer of a stack any process of the user can
//! write - and an empty string meant "no check": whoever could write that file, or answer at the
//! update address, installed what they liked (REVIEW Y1, Y2). Now:
//!
//! - [`UPDATE_ROOT_KEYS`] names the ROOT key by its hash (the current one and, during a rotation,
//!   the next). It is EMPTY until the owner's key ceremony - nothing is generated or guessed here -
//!   and an empty list is "updates are not available in this build" ([`NoRootKey`]), never "unsigned
//!   updates are fine". What the key vouches for is azlin-app-release's to check.
//! - [`UPDATE_SOURCES`] says where the list of the releases and their files are. An address is no
//!   anchor: what comes from there is believed for its signature, whoever sends it.
//! - [`update_policy`] is the one function that turns an app's configuration into an
//!   [`UpdatePolicy`]. A build with the cargo feature `test-hooks` also reads the config's
//!   `updates.root_public_key` and `updates.allow_unsigned` (an E2E stack signs its fixtures with
//!   a throwaway key, or says it wants none); a shipped build never does.
//!
//! The same holds for the places a CREDENTIAL travels to (REVIEW K20, P7, X-AR5b-23): the token
//! server, the S3 endpoint and the OAuth endpoints of the providers. A drive token, a refresh
//! token or an authorization code goes to the address a run resolves; if that address came from a
//! file, a variable or a switch, whoever can write one of them chooses where the secret goes.
//! A shipped build therefore resolves them from constants ([`TOKEN_SERVER`], the providers'
//! table in azlin-storage) and starts from the LIVE profile ([`DEFAULT_PROFILE`]), not from the
//! local stack; a `test-hooks` build keeps the layers (the profile's local stack, the file, the
//! environment, the switches) as before.
//!
//! No azul types here: tested without a window.

use std::fmt;

use crate::azlin_config::{Profile, UpdatesSection};

/// The words a build made with the cargo feature `test-hooks` carries in its binary (a `#[used]`
/// static that [`update_policy`] and [`token_server_choice`] read): a test build takes the update
/// anchor, the endpoints and the drive's token server from files, variables and switches, so
/// nothing signed and shipped may be one. cargo unifies features across the packages of one build,
/// and `cargo build --release --workspace --all-targets` turns a dev-dependency's `test-hooks` on
/// for every binary: this marker is what `scripts/sign-release.sh release` and the CI step
/// `scripts/check_no_test_hooks.py` look for in a binary (X-DELTA-AZDRIVE-KEYS-37). A shipped
/// build never refers to the constant, so its binary does not hold the bytes.
pub const TEST_HOOKS_MARKER: &str =
    "AZLIN-BUILD-MARKER:test-hooks:the-anchors-of-this-build-come-from-files";

/// The marker in a test build's binary.
#[cfg(feature = "test-hooks")]
#[used]
static TEST_HOOKS_IN_THIS_BINARY: &str = TEST_HOOKS_MARKER;

/// Keeps the marker in every binary that asks for an anchor (a linker that drops what nothing
/// reads would drop it otherwise).
#[cfg(feature = "test-hooks")]
fn keep_marker() {
    std::hint::black_box(TEST_HOOKS_IN_THIS_BINARY);
}

/// The live token server: the one address a shipped build sends a drive token to. The profile
/// table ([`Profile::Production`]) reads it from here.
pub const TOKEN_SERVER: &str = "https://token.azlin.io";

/// The live meetings service of AzMeet, AzChat and AzCalendar, which the profile table reads from here. Unlike the token server it is a
/// setting: a company names its own, and `off` takes it out.
pub const MEETINGS_SERVICE: &str = "https://meet.azlin.io";

/// Who signs Azlin's prices: `g<N>:<name of the root key>:<name of the cluster>`
/// (`azlin_cluster_map::prices::PriceAnchor`). The apps show a price of Azlin only when a map key signed it for which this root key
/// vouches, from generation N on. A new map key needs no new build: the answer with the prices brings the root key's word for it.
/// After a theft the next build names the generation that replaced the stolen key.
///
/// OWNER INPUT: EMPTY until the operator's root key exists (`azctl map key show` prints this line). While it is empty the prices are
/// what the live token server answers over TLS, as before. The prices of another storage operator are checked in every build, with
/// what its card says ([`crate::operators`]).
pub const PRICES_SIGNED_BY: Option<&str> = None;

/// The profile whose addresses are the bottom layer when nothing names one: the LIVE service in a
/// shipped build, the local stack in a test build (`test-hooks`). A release that started from the
/// local profile talked to `http://127.0.0.1:8081` (REVIEW P7); a test that forgets its config
/// must be built with `test-hooks` anyway, and then it gets the local stack, never the live one.
pub const DEFAULT_PROFILE: Profile = if layers_honoured() {
    Profile::Local
} else {
    Profile::Production
};

/// Whether a run may take an address a credential goes to from its layers - the shared config's
/// `endpoints`, the environment, the switches - instead of from the build's constants. Only a
/// build with the cargo feature `test-hooks` may.
#[must_use]
pub const fn layers_honoured() -> bool {
    cfg!(feature = "test-hooks")
}

/// The token server an Azlin drive's refreshes go to. A shipped build: `resolved` (what the run
/// resolved: [`TOKEN_SERVER`]), whatever the drive's entry in `drives.json` names - a file a
/// same-user process can write must not redirect where a rotated drive token is sent. A test
/// build: the one the entry names, else the run's. `honour_entry` is whether this build may take
/// the address from the drive's entry ([`layers_honoured`]); the callers test both choices with
/// it - a build under test has appkit's `test-hooks` on, so only an explicit choice reaches the
/// shipped branch.
///
/// THE one function that chooses (X-DELTA-STRUCT3-11): azlin-cloud-kit's `azlin_target_choice` asks it for
/// a drive's entry (`open_azlin` builds the account over its answer) and AzMail's account, which has
/// no entry, asks it for its own rule; `token_server_gate` counts every use, so a third place that
/// chooses is a finding. Its twin `token_server_for`, which the account's constructor asked
/// again on its own, is gone. It stays `pub` because both callers are in other crates (X-DELTA-STRUCT4-5 asked
/// whether it could be crate-private like the kit's `azlin_target_choice`): the kit's `azlin_target` passes the
/// build's `layers_honoured()`, AzMail's account passes `true` after its own shipped-build guard, and the gate counts
/// every call.
#[must_use]
pub fn token_server_choice<'a>(
    honour_entry: bool,
    named_by_entry: &'a str,
    resolved: &'a str,
) -> &'a str {
    #[cfg(feature = "test-hooks")]
    keep_marker();
    let named = named_by_entry.trim();
    if honour_entry && !named.is_empty() {
        named
    } else {
        resolved.trim()
    }
}

/// The ROOT key(s) of the updates of every Azlin app: the current one and, while a rotation is under
/// way, the next. An entry is `number:suite:SHA-384 of the public key`, the line that
/// `azlin-release pin` prints (libs/app-release).
///
/// PLACEHOLDER: this list is EMPTY until the owner's key ceremony (REVIEW Y1, ARCH28 question Q1).
/// Nothing generates a key pair or guesses a key; an empty list makes the whole update chain
/// refuse - the manager and the apps say "updates are not available in this build". To ship
/// updates, replace the empty list with the line the ceremony printed
/// (scripts/release_custody/ROOT_KEY.md); the test `every_compiled_root_key_parses` then pins that
/// it is one.
pub const UPDATE_ROOT_KEYS: &[&str] = &[];

/// The lowest number of a RELEASE key that this build still takes. Raised in the same change that
/// publishes the next release key, so a computer that has never seen an update does not believe the
/// key that was replaced either.
pub const UPDATE_KEY_FLOOR: u64 = 1;

/// A place that carries updates: the address of the list of a channel, and of a file of a release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UpdateSource {
    /// `{channel}` is `stable` or `beta`.
    pub list: &'static str,
    /// `{folder}`, `{tag}` and `{name}` are filled in from the signed list.
    pub file: &'static str,
}

/// Where a build looks for updates when its config names no other source: our own address first
/// (doc/workers/downloads), then the files of the GitHub release that it copies. Both only carry
/// ([`UPDATE_ROOT_KEYS`] vouches), so losing one of them loses nothing.
pub const UPDATE_SOURCES: [UpdateSource; 2] = [
    UpdateSource {
        list: "https://azlin.io/dl/updates/{channel}.json",
        file: "https://azlin.io/dl/{folder}/{name}",
    },
    UpdateSource {
        list: "https://github.com/fschutt/azul/releases/download/app-updates/{channel}.json",
        file: "https://github.com/fschutt/azul/releases/download/{tag}/{name}",
    },
];

/// The newest release of an app that a FIRST install must not take, per app key: `(key, version)`.
///
/// An install that has never run has no marks (the highest version seen, the key generation) to
/// refuse an older release with, so a manifest that lists a release the vendor signed once - one
/// with a known flaw, under a signing-key statement that has not expired - would install it, and
/// every later check would only compare with what was installed (X-DELTA-AZDRIVE-KEYS-33). The
/// manager asks for a release NEWER than the entry ([`release_floor`]). EMPTY until the vendor has
/// retired a release: the entry is raised with the release that retires an older one, in the same
/// change as the key generation that does (`doc/guide/en/deploying/signing-updates.md`); tests
/// pin that each entry is a version a file can carry, and that it names an app the manager offers.
pub const RELEASE_FLOORS: &[(&str, &str)] = &[];

/// The version a first install of the app `key` must be newer than: its entry in `floors`
/// ([`RELEASE_FLOORS`] in a build), else `"0"` (any release).
#[must_use]
pub fn release_floor<'a>(floors: &'a [(&'a str, &'a str)], key: &str) -> &'a str {
    floors
        .iter()
        .find(|(app, _)| *app == key)
        .map_or("0", |&(_, version)| version)
}

/// The sentence every UI starts with when a build cannot prove an update.
pub const NOT_AVAILABLE: &str = "updates are not available in this build";

/// The root key(s) an update's signature chain ends in, each checked to be the name of a key
/// (`number:suite:SHA-384`), and the lowest release key that counts. There is no empty value and no
/// `Default`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootKeys {
    pins: Vec<String>,
    key_floor: u64,
}

impl RootKeys {
    /// Reads one or more entries separated by commas or white space. The lowest release key is this
    /// build's ([`UPDATE_KEY_FLOOR`]).
    ///
    /// # Errors
    ///
    /// Why the text is no list of keys: an empty text, or an entry that names no key (a typo in the
    /// second one does not leave the first one standing alone).
    pub fn parse(text: &str) -> Result<RootKeys, String> {
        let pins = text
            .split([',', ' ', '\t', '\r', '\n'])
            .filter(|entry| !entry.is_empty())
            .map(|entry| {
                if names_a_root(entry) {
                    Ok(entry.to_string())
                } else {
                    Err(format!(
                        "{entry:?} names no root key (number:suite:SHA-384 of the public key)"
                    ))
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        if pins.is_empty() {
            return Err("there is no key in it".to_string());
        }
        Ok(RootKeys {
            pins,
            key_floor: UPDATE_KEY_FLOOR,
        })
    }

    /// The entries as one text (comma-separated).
    #[must_use]
    pub fn as_text(&self) -> String {
        self.pins.join(",")
    }

    /// The lowest number of a release key that counts.
    #[must_use]
    pub const fn key_floor(&self) -> u64 {
        self.key_floor
    }
}

/// Whether `entry` has the form of azlin-app-release's `RootPin`. That library reads it for real; this
/// crate is linked by programs that install nothing and has no use for the rest of it. A test of
/// azlin-appkit, which has both, holds the two to the same answers.
fn names_a_root(entry: &str) -> bool {
    let number = |text: &str, most: usize| {
        (1..=most).contains(&text.len())
            && !text.starts_with('0')
            && text.bytes().all(|b| b.is_ascii_digit())
    };
    let mut parts = entry.split(':');
    let (Some(n), Some(suite), Some(digits), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    number(n, 15)
        && number(suite, 5)
        && suite.parse::<u16>().is_ok()
        && digits.len() == 96
        && digits
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// What an app's updates have to prove.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdatePolicy {
    /// The whole chain (azlin-app-release): the root names the release key, the release key signs
    /// the list, the list names every file by its hash. What a shipped build uses.
    Signed(RootKeys),
    /// The sha256 pin of an unsigned manifest only: it protects against corruption and a swapped
    /// file, not against whoever can write the manifest. Only a test build can have it (a config
    /// that spells `updates.allow_unsigned`), and every UI says "unsigned".
    DigestOnly,
}

impl UpdatePolicy {
    /// Whether this policy checks a signature chain.
    #[must_use]
    pub fn is_signed(&self) -> bool {
        matches!(self, UpdatePolicy::Signed(_))
    }
}

/// Why a build has no [`UpdatePolicy`]: it cannot prove an update, so it installs none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoRootKey {
    /// The build carries no root key ([`UPDATE_ROOT_KEYS`] is empty) and a test config spells
    /// none.
    Missing,
    /// A key is there but it is no key: why. An unreadable anchor refuses, it never means "no
    /// check".
    Unreadable(String),
}

impl fmt::Display for NoRootKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoRootKey::Missing => write!(f, "{NOT_AVAILABLE}: it carries no update root key"),
            NoRootKey::Unreadable(why) => {
                write!(
                    f,
                    "{NOT_AVAILABLE}: its update root key is unreadable ({why})"
                )
            }
        }
    }
}

impl std::error::Error for NoRootKey {}

/// The policy of the keys `keys` (a build's [`UPDATE_ROOT_KEYS`]).
fn policy_of(keys: &[&str]) -> Result<UpdatePolicy, NoRootKey> {
    if keys.is_empty() {
        return Err(NoRootKey::Missing);
    }
    RootKeys::parse(&keys.join(","))
        .map(UpdatePolicy::Signed)
        .map_err(NoRootKey::Unreadable)
}

/// What the config of a TEST build says (`updates.root_public_key`, `updates.allow_unsigned`);
/// `None` when it says nothing, so the compiled keys decide. A key beats `allow_unsigned`, and a
/// key that is no key is an error even beside it.
#[cfg(feature = "test-hooks")]
fn test_policy(updates: &UpdatesSection) -> Result<Option<UpdatePolicy>, NoRootKey> {
    let key = updates
        .raw("root_public_key")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|key| !key.is_empty());
    if let Some(text) = key {
        return RootKeys::parse(text)
            .map(|keys| Some(UpdatePolicy::Signed(keys)))
            .map_err(NoRootKey::Unreadable);
    }
    // collapse-ok: a missing or non-boolean choice is "not allowed", the refusing answer.
    let allow = updates
        .raw("allow_unsigned")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    Ok(allow.then_some(UpdatePolicy::DigestOnly))
}

/// The policy an app's configuration gives its updates: the compiled [`UPDATE_ROOT_KEYS`], and in
/// a test build (feature `test-hooks`) what `updates` of the shared config spells besides.
///
/// # Errors
///
/// [`NoRootKey`]: the build carries no root key, or its key is unreadable. Updates are then not
/// available: nothing is staged and nothing is installed.
pub fn update_policy(updates: &UpdatesSection) -> Result<UpdatePolicy, NoRootKey> {
    update_policy_with(UPDATE_ROOT_KEYS, updates)
}

/// [`update_policy`] for the compiled keys `keys` instead of this build's [`UPDATE_ROOT_KEYS`]: the
/// seam the manager carries its keys through, so that an unarmed build (no key) and an armed one
/// (the owner's key) are both under test whatever the constant says today - the tests of the
/// manager and its screens used to pass only while the constant was empty.
///
/// # Errors
///
/// As [`update_policy`].
pub fn update_policy_with(
    keys: &[&str],
    updates: &UpdatesSection,
) -> Result<UpdatePolicy, NoRootKey> {
    #[cfg(feature = "test-hooks")]
    {
        keep_marker();
        if let Some(policy) = test_policy(updates)? {
            return Ok(policy);
        }
    }
    // A shipped build does not look at the config for an anchor.
    #[cfg(not(feature = "test-hooks"))]
    let _ = updates;
    policy_of(keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::azlin_config::AzlinConfig;

    /// Two entries in the right form: the hash of three letters, and one of nothing. Keys of nobody.
    const KEY: &str = "1:3:cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7";
    const OTHER: &str = "2:3:38b060a751ac96384cd9327eb1b1e36a21fdb71114be07434c0cc7bf63f6e1da274edebfe76f65fbd51ad2f14898b95b";

    fn updates(json: &str) -> UpdatesSection {
        AzlinConfig::parse(json).0.updates
    }

    /// REVIEW K20: where a rotated drive token goes is not a thing a file can say in a shipped build.
    #[test]
    fn k20_a_drive_entry_names_the_token_server_in_a_test_build_and_never_in_a_shipped_one() {
        let live = "https://token.azlin.io";
        assert_eq!(
            token_server_choice(false, "https://evil.example", live),
            live
        );
        assert_eq!(token_server_choice(false, "", live), live);
        assert_eq!(
            token_server_choice(true, "http://127.0.0.1:18081", live),
            "http://127.0.0.1:18081"
        );
        assert_eq!(
            token_server_choice(true, "  ", live),
            live,
            "an entry that names none"
        );
        assert_eq!(
            token_server_choice(true, "", " http://127.0.0.1:8081 "),
            "http://127.0.0.1:8081"
        );
        // And what this build does.
        let named = "http://127.0.0.1:18081";
        let chosen = token_server_choice(layers_honoured(), named, live);
        if layers_honoured() {
            assert_eq!(chosen, named);
        } else {
            assert_eq!(chosen, live);
        }
    }

    #[test]
    fn p7_the_default_profile_is_the_live_service_except_in_a_test_build() {
        if layers_honoured() {
            assert_eq!(DEFAULT_PROFILE, Profile::Local);
        } else {
            assert_eq!(DEFAULT_PROFILE, Profile::Production);
        }
        assert_eq!(
            Profile::Production.default_for(crate::azlin_config::Endpoint::Token),
            Some(TOKEN_SERVER)
        );
        assert!(TOKEN_SERVER.starts_with("https://"));
    }

    /// X-DELTA-AZDRIVE-KEYS-33: a first install has no marks, so the floor of an app is what it
    /// is asked to be newer than: the app's entry of the table, else any release.
    #[test]
    fn x_delta_azdrive_keys_33_the_floor_of_a_first_install_is_the_apps_entry_else_any_release() {
        let floors: &[(&str, &str)] = &[("azwriter", "1.4.2"), ("azmail", "0.9")];
        assert_eq!(release_floor(floors, "azwriter"), "1.4.2");
        assert_eq!(release_floor(floors, "azmail"), "0.9");
        assert_eq!(
            release_floor(floors, "azsheets"),
            "0",
            "an app the vendor retired nothing of"
        );
        assert_eq!(release_floor(&[], "azwriter"), "0");
        // what is compiled in: every entry a version a file can carry, one entry per app
        let mut keys: Vec<&str> = Vec::new();
        for (key, version) in RELEASE_FLOORS {
            assert!(
                crate::update::safe_version(version)
                    && version.starts_with(|c: char| c.is_ascii_digit()),
                "{key}: {version:?} is no version"
            );
            assert!(!keys.contains(key), "{key} has two floors");
            keys.push(key);
        }
    }

    #[test]
    fn every_compiled_root_key_parses() {
        for key in UPDATE_ROOT_KEYS {
            assert!(RootKeys::parse(key).is_ok(), "{key}");
        }
        // And what the constant makes of it: no keys, no updates; keys, a signed policy.
        let keys = UPDATE_ROOT_KEYS.to_vec();
        let policy = policy_of(&keys);
        assert_eq!(policy.is_err(), keys.is_empty());
        if let Err(why) = policy {
            assert_eq!(
                why,
                NoRootKey::Missing,
                "a constant that does not parse is not a placeholder"
            );
        }
    }

    #[test]
    fn y1_no_key_is_no_updates_and_a_key_that_is_none_is_an_error_not_a_pass() {
        assert_eq!(policy_of(&[]), Err(NoRootKey::Missing));
        let signed = policy_of(&[KEY]).expect("a key");
        assert!(signed.is_signed());
        let rotating = policy_of(&[KEY, OTHER]).expect("the current and the next");
        assert!(
            matches!(&rotating, UpdatePolicy::Signed(k) if k.as_text() == format!("{KEY},{OTHER}"))
        );
        let minisign = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
        for bad in [
            &["junk"][..],
            &[KEY, "junk"][..],
            &[""][..],
            &["  "][..],
            &[minisign][..],
        ] {
            assert!(
                matches!(policy_of(bad), Err(NoRootKey::Unreadable(_))),
                "{bad:?} is no key"
            );
        }
        // The sentence the UIs show.
        assert!(NoRootKey::Missing.to_string().starts_with(NOT_AVAILABLE));
        assert!(NoRootKey::Unreadable("x".into())
            .to_string()
            .contains("(x)"));
    }

    #[test]
    fn root_keys_are_read_from_a_list_and_a_typo_spoils_the_list() {
        assert_eq!(
            RootKeys::parse(&format!(" {KEY} ,\n{OTHER}"))
                .unwrap()
                .as_text(),
            format!("{KEY},{OTHER}")
        );
        assert!(RootKeys::parse("").is_err());
        assert!(RootKeys::parse(" ,  ").is_err());
        assert!(RootKeys::parse(&format!("{KEY} oops")).is_err());
        assert!(
            RootKeys::parse(&KEY.to_uppercase()).is_err(),
            "one spelling only"
        );
        assert_eq!(RootKeys::parse(KEY).unwrap().key_floor(), UPDATE_KEY_FLOOR);
        const { assert!(UPDATE_KEY_FLOOR >= 1) };
    }

    /// Two sources, both over https, on two hosts: one that is away does not stop the updates.
    #[test]
    fn the_sources_are_two_places_and_fill_in_what_the_list_says() {
        let host = |url: &str| url.split('/').nth(2).unwrap_or_default().to_string();
        for source in UPDATE_SOURCES {
            assert!(
                source.list.starts_with("https://") && source.file.starts_with("https://"),
                "{source:?}"
            );
            assert!(
                source.list.contains("{channel}") && source.file.ends_with("/{name}"),
                "{source:?}"
            );
            assert_eq!(host(source.list), host(source.file));
        }
        assert_ne!(host(UPDATE_SOURCES[0].list), host(UPDATE_SOURCES[1].list));
    }

    /// REVIEW Y2: the config file is the lowest layer of the stack, writable by any process of
    /// the user. A shipped build must not take its update anchor from it.
    #[cfg(not(feature = "test-hooks"))]
    #[test]
    fn y2_a_shipped_build_ignores_the_root_key_and_the_unsigned_choice_in_the_config_file() {
        let planted = updates(&format!(
            r#"{{"updates": {{"root_public_key": "{KEY}", "allow_unsigned": true}}}}"#
        ));
        // Whatever the constant says today (it is empty until the key ceremony): with no key
        // compiled in the planted file gives no anchor, with one compiled in the file does not
        // override it.
        assert_eq!(update_policy_with(&[], &planted), Err(NoRootKey::Missing));
        assert_eq!(
            update_policy_with(&[], &UpdatesSection::default()),
            Err(NoRootKey::Missing)
        );
        let compiled = update_policy_with(&[OTHER], &planted).expect("the compiled key");
        assert!(
            matches!(&compiled, UpdatePolicy::Signed(k) if k.as_text() == OTHER),
            "the compiled key, not the file's: {compiled:?}"
        );
        assert_eq!(update_policy(&planted), policy_of(UPDATE_ROOT_KEYS));
    }

    /// X-DELTA-AZDRIVE-KEYS-37: the build that honours files carries its marker, and a shipped
    /// one does not refer to it. (That the bytes are or are not in the BINARY is checked by
    /// `scripts/check_no_test_hooks.py` in CI, on the built binaries.)
    #[test]
    fn x_delta_azdrive_keys_37_only_a_test_build_holds_the_marker() {
        assert!(TEST_HOOKS_MARKER.starts_with("AZLIN-BUILD-MARKER:test-hooks:"));
        #[cfg(feature = "test-hooks")]
        assert_eq!(TEST_HOOKS_IN_THIS_BINARY, TEST_HOOKS_MARKER);
        assert_eq!(layers_honoured(), cfg!(feature = "test-hooks"));
    }

    #[cfg(feature = "test-hooks")]
    #[test]
    fn a_test_build_takes_the_root_key_and_the_unsigned_choice_from_the_config() {
        let signed = updates(&format!(r#"{{"updates": {{"root_public_key": "{KEY}"}}}}"#));
        assert!(update_policy(&signed).expect("a key").is_signed());
        // A key wins over allow_unsigned: the choice never lowers a chain that is configured.
        let both = updates(&format!(
            r#"{{"updates": {{"root_public_key": "{KEY}", "allow_unsigned": true}}}}"#
        ));
        assert!(update_policy(&both).expect("a key").is_signed());
        // The one way to a policy without a key is to spell it out.
        let spelled = updates(r#"{"updates": {"allow_unsigned": true}}"#);
        assert_eq!(update_policy(&spelled), Ok(UpdatePolicy::DigestOnly));
        // A key that is no key refuses, allow_unsigned or not.
        let typo =
            updates(r#"{"updates": {"root_public_key": "1:3:typo", "allow_unsigned": true}}"#);
        assert!(matches!(
            update_policy(&typo),
            Err(NoRootKey::Unreadable(_))
        ));
        // Nothing spelled, nothing compiled: no updates.
        assert_eq!(update_policy(&updates("{}")), policy_of(UPDATE_ROOT_KEYS));
        let falsey = updates(r#"{"updates": {"allow_unsigned": "yes"}}"#);
        assert_eq!(
            update_policy(&falsey),
            policy_of(UPDATE_ROOT_KEYS),
            "not a boolean: not allowed"
        );
    }
}

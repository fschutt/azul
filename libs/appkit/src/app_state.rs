//! An app's state as JSON: the one way every app says "this is my state, this is how it is written, this is how the
//! parts that are not data are made again".
//!
//! Why: a scenario of the e2e runner (`setup.app_state`), the debug server (`set_app_state`) and a screenshot of the
//! website set a whole app state from JSON. That works only when the app's ROOT `RefAny` carries working serialize and
//! deserialize hooks, and a plain `RefAny::new(state)` has none. The state of an app is mostly not data: windows,
//! sockets, threads, keyrings, a kit, file handles. Those are never written. They are made again, from in-memory
//! fixtures or from a folder the run owns, when a state is read.
//!
//! The trait is `SceneState`, not `AppState`: nine apps have a type of their own named `AppState`.
//!
//! What an app writes (a few lines for a state that is plain data, a scene type for the rest):
//!
//! ```ignore
//! // A state that is already plain data: its runtime fields are `#[serde(skip)]` and `Default`.
//! #[derive(Clone, Serialize, Deserialize)]
//! #[serde(deny_unknown_fields)]
//! struct Calc { display: String, #[serde(skip)] clock: Clock }
//! azul_appkit::plain_app_state!(Calc, kind = "azcalculator", version = 1);
//!
//! // A state with runtime parts that need a say: a scene type holds the data, `from_scene` makes the rest.
//! impl SceneState for DriveState {
//!     const KIND: &'static str = "azdrive";
//!     const VERSION: u32 = 1;
//!     type Scene = DriveScene;
//!     fn to_scene(&self) -> DriveScene { DriveScene::of(self) }
//!     fn from_scene(scene: DriveScene, _version: u32) -> Result<Self, String> { DriveState::from_scene(scene) }
//! }
//!
//! // At the start, in place of `RefAny::new(state)` (feature `azul`):
//! let root = azul_appkit::app_state_ref_any::state_ref_any(state);
//! ```
//!
//! And one test per state type: `app_state::check_state_type(&sample)` (it writes the state, reads it back, writes it
//! again and compares, and checks that an unknown field and a newer version are refused).
//!
//! The text is an envelope, so that an old scene fails with a message instead of a crash:
//!
//! ```json
//! { "kind": "azdrive", "version": 1, "state": { ... the scene ... } }
//! ```
//!
//! - `kind` names the app's format: a state of another app is refused by name.
//! - `version` is the format's number. [`SceneState::VERSION`] is the newest this build reads and writes,
//!   [`SceneState::OLDEST_VERSION`] the oldest it still reads (`from_scene` is told which one it got and converts). A
//!   newer or an older one is refused with the numbers this build reads.
//! - `state` is the scene, and its types say `#[serde(deny_unknown_fields)]`: a field the build does not know is a
//!   failure with its name, never a silent drop. `check_state_type` fails for a scene type without it.
//! - The text is capped at [`MAX_STATE_BYTES`]; a longer one is refused with its size and the cap before it is parsed.
//!
//! No global state: the hooks are generic functions, one pair per state type, and live in the `RefAny` that carries them.
//!
//! Plain Rust, tested without a window; the hooks that need libazul are in `app_state_ref_any` (feature `azul`).

use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};

/// The longest text of one state this build reads: 16 MiB, the cap of the e2e runner (`layout::e2e::limits`). A state
/// made for a picture or a test lists a few drives, rows and dialogs, and takes a few hundred KiB at most.
pub const MAX_STATE_BYTES: usize = 16 << 20;

/// An app's state type: how it is written as a scene and how it is made again from one.
pub trait SceneState: Sized + 'static {
    /// The name of the app's format, in the envelope (`"azdrive"`). A state of another kind is refused.
    const KIND: &'static str;
    /// The newest version of the scene this build writes and reads. From 1 up; bump it when a scene written before
    /// cannot be read as it is.
    const VERSION: u32;
    /// The oldest version this build still reads; [`SceneState::from_scene`] is told which one came and converts it.
    /// Defaults to the newest: an older scene is refused.
    const OLDEST_VERSION: u32 = Self::VERSION;
    /// The data of the state, as the scenes spell it. Its types say `#[serde(deny_unknown_fields)]`.
    type Scene: Serialize + DeserializeOwned;

    /// The data of this state. Runtime parts (handles, threads, sockets, keyrings) are not in it.
    fn to_scene(&self) -> Self::Scene;

    /// A state made from `scene`, which was written as `version`. The runtime parts are made here, from in-memory
    /// fixtures or from folders the run owns: nothing of the user's computer, no keyring, no network. A scene that
    /// cannot be made into a state is refused with the reason.
    ///
    /// # Errors
    ///
    /// The reason, as a sentence, when the scene does not make a state.
    fn from_scene(scene: Self::Scene, version: u32) -> Result<Self, String>;
}

/// Why a state was not written or read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    /// The text is longer than the cap.
    TooLarge { bytes: usize, cap: usize },
    /// The text is not JSON.
    NotJson(String),
    /// The JSON is not an envelope (`kind`, `version`, `state`): what is wrong with it.
    NotAnEnvelope(String),
    /// The envelope names another app's format.
    WrongKind { found: String, expected: &'static str },
    /// The scene was made by a newer build.
    TooNew { found: u32, oldest: u32, newest: u32 },
    /// The scene is older than this build reads.
    TooOld { found: u32, oldest: u32, newest: u32 },
    /// The scene does not fit the types of the app (an unknown field, a value of the wrong type).
    Scene(String),
    /// The scene fits, and the app could not make a state from it.
    Rebuild(String),
    /// The state could not be written as JSON.
    Encode(String),
}

impl std::fmt::Display for StateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge { bytes, cap } => {
                write!(f, "the state is {bytes} bytes of JSON, over the cap of {cap} bytes")
            }
            Self::NotJson(why) => write!(f, "the state is not JSON: {why}"),
            Self::NotAnEnvelope(why) => write!(
                f,
                "the state is not an envelope of the form {{\"kind\": ..., \"version\": ..., \"state\": {{...}}}}: {why}"
            ),
            Self::WrongKind { found, expected } => {
                write!(f, "the state is of kind \"{found}\", this app reads kind \"{expected}\"")
            }
            Self::TooNew { found, oldest, newest } => write!(
                f,
                "the state has version {found}, this build reads versions {oldest} to {newest}: it was made by a newer build"
            ),
            Self::TooOld { found, oldest, newest } => write!(
                f,
                "the state has version {found}, this build reads versions {oldest} to {newest}: it is older than this build reads and needs converting"
            ),
            Self::Scene(why) => write!(f, "the state does not fit this app: {why}"),
            Self::Rebuild(why) => write!(f, "the app could not make a state from it: {why}"),
            Self::Encode(why) => write!(f, "the state could not be written as JSON: {why}"),
        }
    }
}

impl std::error::Error for StateError {}

/// The envelope of `state`, as a JSON value.
///
/// # Errors
///
/// [`StateError::Encode`] when the scene cannot be written as JSON.
pub fn encode_value<S: SceneState>(state: &S) -> Result<Value, StateError> {
    let scene = serde_json::to_value(state.to_scene()).map_err(|e| StateError::Encode(e.to_string()))?;
    Ok(json!({ "kind": S::KIND, "version": S::VERSION, "state": scene }))
}

/// The envelope of `state`, as compact JSON text.
///
/// # Errors
///
/// [`StateError::Encode`] when the scene cannot be written as JSON.
pub fn encode<S: SceneState>(state: &S) -> Result<String, StateError> {
    let value = encode_value(state)?;
    serde_json::to_string(&value).map_err(|e| StateError::Encode(e.to_string()))
}

/// The envelope of `state`, as indented JSON text (a scene file a person reads and edits).
///
/// # Errors
///
/// [`StateError::Encode`] when the scene cannot be written as JSON.
pub fn encode_pretty<S: SceneState>(state: &S) -> Result<String, StateError> {
    let value = encode_value(state)?;
    serde_json::to_string_pretty(&value).map_err(|e| StateError::Encode(e.to_string()))
}

/// A state from the envelope in `text`, at most [`MAX_STATE_BYTES`] long.
///
/// # Errors
///
/// A [`StateError`] naming what is wrong: the size, the JSON, the envelope, the kind, the version, the scene.
pub fn decode<S: SceneState>(text: &str) -> Result<S, StateError> {
    decode_capped(text, MAX_STATE_BYTES)
}

/// [`decode`] with a cap of `max_bytes` (a test of the cap; a library job that needs more says so here).
///
/// # Errors
///
/// A [`StateError`] naming what is wrong: the size, the JSON, the envelope, the kind, the version, the scene.
pub fn decode_capped<S: SceneState>(text: &str, max_bytes: usize) -> Result<S, StateError> {
    if text.len() > max_bytes {
        return Err(StateError::TooLarge { bytes: text.len(), cap: max_bytes });
    }
    let value: Value = serde_json::from_str(text).map_err(|e| StateError::NotJson(e.to_string()))?;
    decode_value(value)
}

/// A state from the envelope `value`.
///
/// # Errors
///
/// A [`StateError`] naming what is wrong: the envelope, the kind, the version, the scene.
pub fn decode_value<S: SceneState>(value: Value) -> Result<S, StateError> {
    let not_envelope = |why: &str| StateError::NotAnEnvelope(why.to_string());
    let Value::Object(mut envelope) = value else {
        return Err(not_envelope("it is not an object"));
    };
    let kind = match envelope.remove("kind") {
        Some(Value::String(kind)) => kind,
        Some(_) => return Err(not_envelope("`kind` is not a string")),
        None => return Err(not_envelope("`kind` is missing")),
    };
    if kind != S::KIND {
        return Err(StateError::WrongKind { found: kind, expected: S::KIND });
    }
    let version = match envelope.remove("version") {
        Some(Value::Number(n)) => n
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .ok_or_else(|| not_envelope("`version` is not a whole number"))?,
        Some(_) => return Err(not_envelope("`version` is not a number")),
        None => return Err(not_envelope("`version` is missing")),
    };
    if version > S::VERSION {
        return Err(StateError::TooNew { found: version, oldest: S::OLDEST_VERSION, newest: S::VERSION });
    }
    if version < S::OLDEST_VERSION {
        return Err(StateError::TooOld { found: version, oldest: S::OLDEST_VERSION, newest: S::VERSION });
    }
    let Some(state) = envelope.remove("state") else {
        return Err(not_envelope("`state` is missing"));
    };
    if let Some(extra) = envelope.keys().next() {
        return Err(StateError::NotAnEnvelope(format!(
            "unknown field `{extra}` next to `kind`, `version` and `state`"
        )));
    }
    let scene: S::Scene = serde_json::from_value(state).map_err(|e| StateError::Scene(e.to_string()))?;
    S::from_scene(scene, version).map_err(StateError::Rebuild)
}

/// The first place where `a` and `b` differ, as a JSON pointer (`""` for the root), for a test's message.
fn first_difference(a: &Value, b: &Value) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (key, left) in x {
                match y.get(key) {
                    Some(right) => {
                        if let Some(rest) = first_difference(left, right) {
                            return Some(format!("/{key}{rest}"));
                        }
                    }
                    None => return Some(format!("/{key}")),
                }
            }
            y.keys().find(|key| !x.contains_key(*key)).map(|key| format!("/{key}"))
        }
        (Value::Array(x), Value::Array(y)) => {
            for (i, (left, right)) in x.iter().zip(y).enumerate() {
                if let Some(rest) = first_difference(left, right) {
                    return Some(format!("/{i}{rest}"));
                }
            }
            (x.len() != y.len()).then(|| format!("/{}", x.len().min(y.len())))
        }
        _ => (a != b).then(String::new),
    }
}

/// What every state type's test asks, with `sample` a state that has something in each part of its scene:
///
/// - the numbers of the format make sense (`1 <= OLDEST_VERSION <= VERSION`), and the kind is not empty;
/// - the state written, read back and written again is the same text (what is not data was made again, and nothing
///   of the data was lost or changed);
/// - a field the scene does not know is refused with its name (the scene types say `#[serde(deny_unknown_fields)]`);
/// - a version newer than the build's and a state of another kind are refused.
///
/// # Errors
///
/// What is wrong, as a sentence.
pub fn check_state_type<S: SceneState>(sample: &S) -> Result<(), String> {
    if S::KIND.is_empty() || S::VERSION == 0 || S::OLDEST_VERSION == 0 || S::OLDEST_VERSION > S::VERSION {
        return Err(format!(
            "the format numbers are wrong: kind \"{}\", versions {} to {} (they start at 1, oldest <= newest)",
            S::KIND,
            S::OLDEST_VERSION,
            S::VERSION
        ));
    }
    let written = encode_value(sample).map_err(|e| e.to_string())?;
    let restored: S = decode_value(written.clone()).map_err(|e| format!("the written state is not read back: {e}"))?;
    let again = encode_value(&restored).map_err(|e| e.to_string())?;
    if let Some(at) = first_difference(&written, &again) {
        return Err(format!("the state is not the same after reading it back: it differs at \"{at}\""));
    }

    let mut with_extra = written.clone();
    match with_extra.get_mut("state").and_then(Value::as_object_mut) {
        Some(scene) => {
            scene.insert("zz_probe_unknown_field".to_string(), json!(1));
        }
        None => return Err("the scene is not a JSON object: an app's scene is a struct".to_string()),
    }
    match decode_value::<S>(with_extra) {
        Ok(_) => {
            return Err(
                "a field the scene does not know was accepted: the scene types need #[serde(deny_unknown_fields)]"
                    .to_string(),
            )
        }
        Err(StateError::Scene(why)) if why.contains("zz_probe_unknown_field") => {}
        Err(other) => return Err(format!("an unknown field was refused, but not by name: {other}")),
    }

    let mut newer = written.clone();
    newer["version"] = json!(S::VERSION + 1);
    if !matches!(decode_value::<S>(newer), Err(StateError::TooNew { .. })) {
        return Err("a version newer than this build's was not refused as too new".to_string());
    }
    let mut other_kind = written;
    other_kind["kind"] = json!("not-this-app");
    if !matches!(decode_value::<S>(other_kind), Err(StateError::WrongKind { .. })) {
        return Err("a state of another kind was not refused".to_string());
    }
    Ok(())
}

/// [`SceneState`] for a state that is already plain data: the scene is the state itself (it is `Clone`, `Serialize` and
/// `Deserialize`, with `#[serde(deny_unknown_fields)]`), and a field that is runtime only is `#[serde(skip)]`, made
/// again by its `Default` or by the `rebuild` function (a `fn(&mut State) -> Result<(), String>`).
///
/// ```ignore
/// azul_appkit::plain_app_state!(Calc, kind = "azcalculator", version = 1);
/// azul_appkit::plain_app_state!(Notes, kind = "aznotes", version = 2, rebuild = Notes::open_handles);
/// ```
#[macro_export]
macro_rules! plain_app_state {
    ($state:ty, kind = $kind:expr, version = $version:expr) => {
        $crate::plain_app_state!($state, kind = $kind, version = $version, rebuild = |_state: &mut $state| Ok(()));
    };
    ($state:ty, kind = $kind:expr, version = $version:expr, rebuild = $rebuild:expr) => {
        impl $crate::app_state::SceneState for $state {
            const KIND: &'static str = $kind;
            const VERSION: u32 = $version;
            type Scene = $state;
            fn to_scene(&self) -> Self::Scene {
                ::core::clone::Clone::clone(self)
            }
            fn from_scene(mut scene: Self::Scene, _version: u32) -> Result<Self, String> {
                let rebuild: fn(&mut $state) -> Result<(), String> = $rebuild;
                rebuild(&mut scene)?;
                Ok(scene)
            }
        }
    };
}

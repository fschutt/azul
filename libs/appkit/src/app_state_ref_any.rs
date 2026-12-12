//! The root `RefAny` of an app with the hooks that read and write its state as JSON ([`crate::app_state`]).
//!
//! `RefAny::new(state)` leaves the serialize and deserialize pointers at zero, so the e2e runner (`setup.app_state`),
//! the debug server (`get_app_state`, `set_app_state`) and the undo of whole states cannot reach the state. The root of
//! an app is made with [`state_ref_any`] instead. The two hooks are generic functions: one pair per state type, taken
//! by address, kept in the `RefAny` that carries them. They hold no state of their own.
//!
//! A hook never panics across the C boundary: a panic of the app's own `to_scene` or `from_scene` becomes the
//! failure the caller reads (a `null` JSON, an `Err` with the reason).

use std::panic::{catch_unwind, AssertUnwindSafe};

use azul::{error::ResultRefAnyString, json::Json, prelude::RefAny, str::String as AzString};

use crate::app_state::{self, SceneState};

/// The root `RefAny` of an app: `state`, with the hooks that write it as a scene and read a scene back.
#[must_use]
pub fn state_ref_any<S: SceneState>(state: S) -> RefAny {
    let mut root = RefAny::new(state);
    register::<S>(&mut root);
    root
}

/// Puts the hooks of the state type `S` on `root`, which holds an `S` (an app that made its root another way).
pub fn register<S: SceneState>(root: &mut RefAny) {
    let serialize: extern "C" fn(RefAny) -> Json = serialize_hook::<S>;
    let deserialize: extern "C" fn(Json) -> ResultRefAnyString = deserialize_hook::<S>;
    root.set_serialize_fn(serialize as usize);
    root.set_deserialize_fn(deserialize as usize);
}

/// The state of `root` as the envelope's JSON; `null` when `root` holds no `S` or the scene cannot be written (the
/// caller reads `null` as "not serializable").
extern "C" fn serialize_hook<S: SceneState>(mut root: RefAny) -> Json {
    let written = catch_unwind(AssertUnwindSafe(|| {
        let state = root.downcast_ref::<S>()?;
        app_state::encode(&*state).ok()
    }));
    match written {
        Ok(Some(text)) => Json::parse(AzString::from(text.as_str()))
            .into_result()
            .unwrap_or_else(|_| Json::null()),
        _ => Json::null(),
    }
}

/// A new root `RefAny` made from the envelope `json`, with the hooks on it; the reason when it cannot be made (the size,
/// the kind, the version, an unknown field, what the app refuses).
extern "C" fn deserialize_hook<S: SceneState>(json: Json) -> ResultRefAnyString {
    let text = json.to_string();
    let made = catch_unwind(AssertUnwindSafe(|| app_state::decode::<S>(text.as_str())));
    match made {
        Ok(Ok(state)) => ResultRefAnyString::Ok(state_ref_any(state)),
        Ok(Err(why)) => ResultRefAnyString::Err(AzString::from(why.to_string().as_str())),
        Err(_) => ResultRefAnyString::Err(AzString::from("the app's code that makes a state from a scene panicked")),
    }
}

//! The envelope, the versions, the cap and the checks of [`crate::app_state`], on two small state types: one that is plain
//! data with a runtime field (the macro), one with a scene type of its own and an older format it still reads.

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::app_state::{
    check_state_type, decode, decode_capped, decode_value, encode, encode_pretty, encode_value, SceneState, StateError,
    MAX_STATE_BYTES,
};

/// A state that is plain data, with a runtime part (`clock`) that is not written and is made again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Calc {
    display: String,
    memory: i64,
    #[serde(skip)]
    clock: u32,
}

impl Calc {
    /// What the runtime part is made again as: the value no scene can hold.
    const CLOCK_OPENED: u32 = 99;

    fn open_clock(calc: &mut Calc) -> Result<(), String> {
        calc.clock = Self::CLOCK_OPENED;
        Ok(())
    }
}

crate::plain_app_state!(Calc, kind = "test-calc", version = 2, rebuild = Calc::open_clock);

/// A state with a scene type: the data is the title and the pin, the window is runtime. Version 1 had no pin.
#[derive(Debug, PartialEq)]
struct Notes {
    title: String,
    pinned: bool,
    window: u32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct NotesScene {
    title: String,
    #[serde(default)]
    pinned: bool,
}

impl SceneState for Notes {
    const KIND: &'static str = "test-notes";
    const VERSION: u32 = 2;
    const OLDEST_VERSION: u32 = 1;
    type Scene = NotesScene;

    fn to_scene(&self) -> NotesScene {
        NotesScene { title: self.title.clone(), pinned: self.pinned }
    }

    fn from_scene(scene: NotesScene, version: u32) -> Result<Self, String> {
        if scene.title.is_empty() {
            return Err("a note needs a title".to_string());
        }
        // Version 1 had no pin: the field is the default there, whatever a hand-written scene says.
        let pinned = version >= 2 && scene.pinned;
        Ok(Notes { title: scene.title, pinned, window: 7 })
    }
}

/// A state whose scene does not refuse an unknown field: `check_state_type` must say so.
struct Loose;

#[derive(Serialize, Deserialize)]
struct LooseScene {
    note: String,
}

impl SceneState for Loose {
    const KIND: &'static str = "test-loose";
    const VERSION: u32 = 1;
    type Scene = LooseScene;
    fn to_scene(&self) -> LooseScene {
        LooseScene { note: "x".to_string() }
    }
    fn from_scene(_scene: LooseScene, _version: u32) -> Result<Self, String> {
        Ok(Loose)
    }
}

/// A state that does not come back as it went out (it drops the pin).
struct Forgetful(bool);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ForgetfulScene {
    pinned: bool,
}

impl SceneState for Forgetful {
    const KIND: &'static str = "test-forgetful";
    const VERSION: u32 = 1;
    type Scene = ForgetfulScene;
    fn to_scene(&self) -> ForgetfulScene {
        ForgetfulScene { pinned: self.0 }
    }
    fn from_scene(_scene: ForgetfulScene, _version: u32) -> Result<Self, String> {
        Ok(Forgetful(false))
    }
}

fn calc() -> Calc {
    Calc { display: "3.14".to_string(), memory: 42, clock: 5 }
}

fn notes() -> Notes {
    Notes { title: "Garden".to_string(), pinned: true, window: 3 }
}

#[test]
fn a_state_is_written_in_an_envelope_with_its_kind_and_version() {
    let value = encode_value(&calc()).expect("a calculator is written");
    assert_eq!(
        value,
        json!({ "kind": "test-calc", "version": 2, "state": { "display": "3.14", "memory": 42 } }),
        "the runtime part is not in the scene"
    );
    let compact = encode(&calc()).expect("compact");
    assert!(!compact.contains('\n'), "{compact}");
    let pretty = encode_pretty(&calc()).expect("pretty");
    assert!(pretty.contains('\n'), "{pretty}");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&pretty).expect("it is JSON"), value);
}

#[test]
fn the_runtime_part_is_made_again_when_a_state_is_read() {
    let text = encode(&calc()).expect("written");
    let back: Calc = decode(&text).expect("read back");
    assert_eq!(back.display, "3.14");
    assert_eq!(back.memory, 42);
    assert_eq!(back.clock, Calc::CLOCK_OPENED, "the clock was not in the text; the app's rebuild made it");
}

#[test]
fn a_scene_type_builds_the_state_and_its_runtime() {
    let text = encode(&notes()).expect("written");
    let back: Notes = decode(&text).expect("read back");
    assert_eq!(back, Notes { title: "Garden".to_string(), pinned: true, window: 7 });
}

#[test]
fn an_older_version_that_is_still_read_is_told_which_one_it_is() {
    let old = json!({ "kind": "test-notes", "version": 1, "state": { "title": "Old", "pinned": true } });
    let back: Notes = decode_value(old).expect("version 1 is still read");
    assert!(!back.pinned, "version 1 had no pin: from_scene was told the version and converted");
}

#[test]
fn a_newer_version_is_refused_with_the_numbers_this_build_reads() {
    let newer = json!({ "kind": "test-notes", "version": 3, "state": { "title": "Later" } });
    let why = decode_value::<Notes>(newer).err().expect("refused");
    assert_eq!(why, StateError::TooNew { found: 3, oldest: 1, newest: 2 });
    let text = why.to_string();
    assert!(text.contains("version 3") && text.contains("versions 1 to 2") && text.contains("newer build"), "{text}");
}

#[test]
fn an_older_version_than_the_oldest_is_refused_and_says_it_needs_converting() {
    let older = json!({ "kind": "test-calc", "version": 1, "state": { "display": "", "memory": 0 } });
    let why = decode_value::<Calc>(older).err().expect("refused");
    assert_eq!(why, StateError::TooOld { found: 1, oldest: 2, newest: 2 });
    assert!(why.to_string().contains("needs converting"), "{why}");
    let zero = json!({ "kind": "test-calc", "version": 0, "state": {} });
    assert!(matches!(decode_value::<Calc>(zero), Err(StateError::TooOld { found: 0, .. })));
}

#[test]
fn the_state_of_another_app_is_refused_by_its_kind() {
    let other = json!({ "kind": "test-notes", "version": 2, "state": { "display": "", "memory": 0 } });
    let why = decode_value::<Calc>(other).err().expect("refused");
    assert_eq!(why, StateError::WrongKind { found: "test-notes".to_string(), expected: "test-calc" });
    assert!(why.to_string().contains("\"test-notes\"") && why.to_string().contains("\"test-calc\""), "{why}");
}

#[test]
fn a_field_the_scene_does_not_know_is_refused_with_its_name() {
    let extra = json!({ "kind": "test-calc", "version": 2, "state": { "display": "", "memory": 0, "colour": "blue" } });
    let why = decode_value::<Calc>(extra).err().expect("refused");
    assert!(matches!(&why, StateError::Scene(text) if text.contains("unknown field `colour`")), "{why}");
}

#[test]
fn a_value_of_the_wrong_type_is_a_scene_failure() {
    let wrong = json!({ "kind": "test-calc", "version": 2, "state": { "display": "", "memory": "many" } });
    assert!(matches!(decode_value::<Calc>(wrong), Err(StateError::Scene(_))));
}

#[test]
fn a_state_the_app_cannot_make_is_refused_with_the_apps_reason() {
    let empty = json!({ "kind": "test-notes", "version": 2, "state": { "title": "" } });
    assert_eq!(decode_value::<Notes>(empty).err(), Some(StateError::Rebuild("a note needs a title".to_string())));
}

#[test]
fn a_text_that_is_not_an_envelope_says_what_is_missing() {
    for (text, missing) in [
        ("[]", "it is not an object"),
        ("{}", "`kind` is missing"),
        (r#"{"kind": 7}"#, "`kind` is not a string"),
        (r#"{"kind": "test-calc"}"#, "`version` is missing"),
        (r#"{"kind": "test-calc", "version": "2"}"#, "`version` is not a number"),
        (r#"{"kind": "test-calc", "version": 2.5}"#, "`version` is not a whole number"),
        (r#"{"kind": "test-calc", "version": -1}"#, "`version` is not a whole number"),
        (r#"{"kind": "test-calc", "version": 2}"#, "`state` is missing"),
    ] {
        let why = decode::<Calc>(text).err().unwrap_or_else(|| panic!("{text} was read"));
        assert!(matches!(&why, StateError::NotAnEnvelope(m) if m.contains(missing)), "{text}: {why}");
    }
    let extra = r#"{"kind": "test-calc", "version": 2, "state": {"display": "", "memory": 0}, "note": 1}"#;
    let why = decode::<Calc>(extra).err().expect("refused");
    assert!(matches!(&why, StateError::NotAnEnvelope(m) if m.contains("unknown field `note`")), "{why}");
}

#[test]
fn a_text_that_is_not_json_is_refused() {
    for text in ["", "{", "not json", "{\"kind\": \"test-calc\",}"] {
        assert!(matches!(decode::<Calc>(text), Err(StateError::NotJson(_))), "{text:?}");
    }
}

#[test]
fn a_text_over_the_cap_is_refused_with_its_size_before_it_is_parsed() {
    let text = encode(&calc()).expect("written");
    let cap = text.len();
    assert!(decode_capped::<Calc>(&text, cap).is_ok(), "a text at the cap is read");
    let why = decode_capped::<Calc>(&text, cap - 1).err().expect("one byte over is refused");
    assert_eq!(why, StateError::TooLarge { bytes: cap, cap: cap - 1 });
    assert!(why.to_string().contains(&cap.to_string()), "names the size: {why}");

    // Garbage over the cap is refused for its size, not for being garbage: nothing parses it.
    let big = "x".repeat(MAX_STATE_BYTES + 1);
    assert_eq!(decode::<Calc>(&big).err(), Some(StateError::TooLarge { bytes: MAX_STATE_BYTES + 1, cap: MAX_STATE_BYTES }));
}

#[test]
fn the_check_of_a_state_type_passes_for_a_good_one() {
    check_state_type(&calc()).expect("the plain state is good");
    check_state_type(&notes()).expect("the state with a scene type is good");
}

#[test]
fn the_check_of_a_state_type_fails_for_a_scene_that_ignores_unknown_fields() {
    let why = check_state_type(&Loose).err().expect("a loose scene is not good");
    assert!(why.contains("deny_unknown_fields"), "{why}");
}

#[test]
fn the_check_of_a_state_type_fails_for_a_state_that_does_not_come_back_as_it_went() {
    let why = check_state_type(&Forgetful(true)).err().expect("a state that forgets is not good");
    assert!(why.contains("differs at \"/state/pinned\""), "{why}");
}

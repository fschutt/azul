//! The page's own words: the chrome of the showcase said in the language of the layout pass.
//!
//! Every word of the page that is not a demonstrated widget's own (a section's title, a widget's caption, the choices of a
//! drop-down, a button's text, a placeholder, an accessible name) is one Fluent message of `resources/en.ftl` and
//! `resources/de.ftl`. English is the engine's fallback and the page's text from before it was translated, word for word:
//! a scenario that looks for "Inputs" finds it in English, and in German it finds "Eingaben".
//!
//! A widget measures, wraps and joins its words, which would take a key apart, so the page says them itself in the pass
//! that builds it. [`Words::of`] asks the layout pass for the language (`LayoutCallbackInfo::get_locale`, which declares
//! that this `layout()` depends on it: a change of the system's language builds the page again) and for the window's
//! localizer. The text of a DOM node that is a key (`AzString::tr`) is translated by the engine itself, in place, as the
//! "Language" block of the display settings shows; a callback says a message with [`said_in_callback`].

use azul::{
    fluent::{FluentArg, FluentArgKV, FluentLocalizerHandle},
    fmt::{FmtArg, FmtValue},
    prelude::*,
    str::{String as AzString, StringPair},
    vec::{FluentArgKVVec, FmtArgVec, StringPairVec},
};

/// The page's words in English: the engine's fallback, and the words the page had before it was translated.
const EN: &str = include_str!("../resources/en.ftl");
/// The page's words in German.
const DE: &str = include_str!("../resources/de.ftl");

/// The page's words, one Fluent resource per language the page speaks (`AppConfig::fluent_locales`): English first, the
/// engine's fallback.
pub(crate) fn resources() -> StringPairVec {
    StringPairVec::from_vec(vec![StringPair::create("en", EN), StringPair::create("de", DE)])
}

/// What a layout pass says its words with: the language of the pass and the window's localizer.
pub(crate) struct Words {
    /// The language of the layout pass (a BCP 47 tag: `de-DE`).
    locale: String,
    /// The window's localizer, made of the page's resources.
    localizer: FluentLocalizerHandle,
}

impl Words {
    /// The words of the layout pass `info`: its language and the window's localizer, or, for a window that has none, one
    /// made of the page's own resources. Asking for the language declares that the layout depends on it.
    pub(crate) fn of(info: &LayoutCallbackInfo) -> Self {
        let localizer = info
            .get_fluent_localizer()
            .into_option()
            .unwrap_or_else(own_localizer);
        Self {
            locale: info.get_locale().as_str().to_string(),
            localizer,
        }
    }

    /// The words in the language `locale`, with a localizer made of the page's own resources (a test, which has no window).
    #[cfg(test)]
    pub(crate) fn in_language(locale: &str) -> Self {
        Self {
            locale: locale.to_string(),
            localizer: own_localizer(),
        }
    }

    /// The message `key` in this pass's language: English where the language has no such message, the key itself where
    /// the page has none.
    pub(crate) fn say(&self, key: &str) -> String {
        self.say_with(key, &[])
    }

    /// [`Words::say`] with the numbers the message names (`{ $count }`).
    pub(crate) fn say_with(&self, key: &str, numbers: &[(&str, i64)]) -> String {
        let args = FmtArgVec::from_vec(
            numbers
                .iter()
                .map(|(name, value)| FmtArg {
                    key: AzString::from(*name),
                    value: FmtValue::Slong(*value),
                })
                .collect(),
        );
        self.localizer
            .translate(self.locale.as_str(), key, args)
            .as_str()
            .to_string()
    }

    /// [`Words::say`] with the texts the message names (`{ $status }`): a state the page reports in its own words, or the
    /// names of the fields that failed.
    pub(crate) fn say_texts(&self, key: &str, texts: &[(&str, &str)]) -> String {
        let args = FmtArgVec::from_vec(
            texts
                .iter()
                .map(|(name, value)| FmtArg {
                    key: AzString::from(*name),
                    value: FmtValue::Str(AzString::from(*value)),
                })
                .collect(),
        );
        self.localizer
            .translate(self.locale.as_str(), key, args)
            .as_str()
            .to_string()
    }

    /// The messages `keys` as the words of a control that takes a list of them: the choices of a segmented control, a radio
    /// group, a drop-down, the crumbs of a path, the steps of a stepper.
    pub(crate) fn strs(&self, keys: &[&str]) -> Vec<AzString> {
        keys.iter().map(|key| AzString::from(self.say(key))).collect()
    }
}

/// A localizer made of the page's own resources: the words of a window that has none, and of a test.
fn own_localizer() -> FluentLocalizerHandle {
    let localizer = FluentLocalizerHandle::default();
    for (tag, source) in [("en", EN), ("de", DE)] {
        let _ = localizer.add_resource(tag, source);
    }
    localizer
}

/// The message `key` with `numbers` in a callback: the engine's translation into the language of the window the callback
/// runs in (the same message [`Words::say_with`] says in the layout pass).
pub(crate) fn said_in_callback(info: &CallbackInfo, key: &str, numbers: &[(&str, i64)]) -> String {
    let args = FluentArgKVVec::from_vec(
        numbers
            .iter()
            .map(|(name, value)| FluentArgKV {
                key: AzString::from(*name),
                value: FluentArg::I32(i32::try_from(*value).unwrap_or(if *value < 0 { i32::MIN } else { i32::MAX })),
            })
            .collect(),
    );
    info.translate(AzString::from(key), args).as_str().to_string()
}

#[cfg(test)]
#[path = "words_test.rs"]
mod words_test;

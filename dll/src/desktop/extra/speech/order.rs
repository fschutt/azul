//! Recognizer selection order. The chain tries recognizers sequentially and falls back on refusal.
//!
//! Measured benchmarks (24 read-speech clips; 12 TTS sentences with vocabulary):
//! - English WER: 5.8% built-in (Whistle) vs. 10.0% system recognizer.
//! - German WER: 7.8% system recognizer vs. 12.6% built-in.
//! - Vocabulary identifiers (`CssError`, `DataTableCell`): system recognizer spelled 3/3 and 2/3 vs. 0/3 and 1/3 built-in.
//!
//! [`Preference::Automatic`] selects the built-in model first for English, and the system recognizer
//! first for other languages, empty (system) language, unconfigured built-in models, or vocabularies
//! containing identifiers ([`super::vocabulary`]). Explicit preferences still fall back on refusal. `std` only.

use super::recognizer::Kind;

/// What an app may ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Preference {
    /// By language and active vocabulary, as measured (see module header).
    #[default]
    Automatic,
    /// The system's recognizer first, the built-in model when it refuses.
    NativeFirst,
    /// The built-in model first, the system's recognizer when it refuses.
    BuiltinFirst,
}

/// Who is asked first, and the clause that says why (for a status line).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Order {
    pub first: Kind,
    pub why: &'static str,
}

/// What an explicit preference says.
const AS_ASKED: &str = "as the app asked";

/// Who is asked first for a call in `language` (a BCP 47 tag; empty for the system's), when the
/// vocabulary does (`identifiers`) or does not hold an identifier and the built-in model is (or
/// is not) ready.
#[must_use]
pub fn choose(preference: Preference, language: &str, identifiers: bool, builtin_ready: bool) -> Order {
    match preference {
        Preference::NativeFirst => Order {
            first: Kind::Native,
            why: AS_ASKED,
        },
        Preference::BuiltinFirst => Order {
            first: Kind::Builtin,
            why: AS_ASKED,
        },
        Preference::Automatic => {
            if !builtin_ready {
                return Order {
                    first: Kind::Native,
                    why: "the built-in recognizer is not set up",
                };
            }
            if identifiers {
                return Order {
                    first: Kind::Native,
                    why: "an identifier is in the vocabulary: the system's recognizer writes it as spelt",
                };
            }
            let primary = language
                .trim()
                .split(['-', '_'])
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            match primary.as_str() {
                "en" => Order {
                    first: Kind::Builtin,
                    why: "English: the built-in model made fewer errors",
                },
                "de" => Order {
                    first: Kind::Native,
                    why: "German: the system's recognizer made fewer errors",
                },
                "" => Order {
                    first: Kind::Native,
                    why: "the system's own language: the system's recognizer first",
                },
                _ => Order {
                    first: Kind::Native,
                    why: "not English or German: the system's recognizer first",
                },
            }
        }
    }
}

#[cfg(test)]
#[path = "order_test.rs"]
mod order_test;

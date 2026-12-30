//! High-level CSS parser producing [`Css`] stylesheets and recoverable warnings.
//!
//! [`new_from_str`] delegates tokenization to `azul_simplecss` and downgrades syntax/property
//! errors into warnings so partially valid CSS still yields usable rules. Supports `@media`,
//! `@theme`, `@os`, `@lang`, `@container`, nesting, `var(...)` chains, and FFI borrowed/owned
//! error pairs.
use alloc::{collections::BTreeMap, string::ToString, vec::Vec};
use core::{fmt, num::ParseIntError};

pub use azul_simplecss::Error as SimplecssError;
use azul_simplecss::Tokenizer;

use crate::{
    limits::ContentLimits,
    rule_room::{Pairs, Room, RuleRoom},
};

/// FFI-safe position of a CSS syntax error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct CssSyntaxErrorPos {
    pub row: usize,
    pub col: usize,
}

impl From<azul_simplecss::ErrorPos> for CssSyntaxErrorPos {
    fn from(p: azul_simplecss::ErrorPos) -> Self {
        Self {
            row: p.row,
            col: p.col,
        }
    }
}

/// FFI-safe wrapper for invalid advance details in CSS syntax errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct CssSyntaxInvalidAdvance {
    /// Expected minimum byte index or advance count during tokenization.
    pub expected: isize,
    /// Total available input length in bytes.
    pub total: usize,
    /// Current parser cursor position when the unexpected EOF occurred.
    pub pos: CssSyntaxErrorPos,
}

/// FFI-safe CSS syntax error type, mirrors `azul_simplecss::Error`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C, u8)]
pub enum CssSyntaxError {
    UnexpectedEndOfStream(CssSyntaxErrorPos),
    InvalidAdvance(CssSyntaxInvalidAdvance),
    UnsupportedToken(CssSyntaxErrorPos),
    UnknownToken(CssSyntaxErrorPos),
}

impl From<SimplecssError> for CssSyntaxError {
    fn from(e: SimplecssError) -> Self {
        match e {
            SimplecssError::UnexpectedEndOfStream(pos) => Self::UnexpectedEndOfStream(pos.into()),
            SimplecssError::InvalidAdvance {
                expected,
                total,
                pos,
            } => Self::InvalidAdvance(CssSyntaxInvalidAdvance {
                expected,
                total,
                pos: pos.into(),
            }),
            SimplecssError::UnsupportedToken(pos) => Self::UnsupportedToken(pos.into()),
            SimplecssError::UnknownToken(pos) => Self::UnknownToken(pos.into()),
        }
    }
}

pub use crate::props::property::CssParsingError;
use crate::{
    corety::{AzString, OptionString},
    css::{
        footnote_area_path,
        AttributeMatchOp, Css, CssAttributeSelector, CssCustomProperty, CssDeclaration,
        CssNthChildSelector, CssPath,
        CssPathPseudoSelector, CssPathSelector, CssRuleBlock, DynamicCssProperty, NodeTypeTag,
        NodeTypeTagParseError, NodeTypeTagParseErrorOwned,
    },
    dynamic_selector::{
        parse_os_version, BoolCondition, DynamicSelector, DynamicSelectorVec, EnvVariable,
        LanguageCondition, MediaType, MinMaxRange, OrientationType, OsCondition, ThemeCondition,
        ENV_DYNAMIC_ID_PREFIX,
    },
    props::{
        basic::parse::parse_parentheses,
        property::{
            parse_combined_css_property, parse_css_property, CombinedCssPropertyType, CssKeyMap,
            CssParsingErrorOwned, CssProperty, CssPropertyType,
        },
    },
};

/// Error that can happen during the parsing of a CSS value
#[derive(Debug, Clone, PartialEq)]
pub struct CssParseError<'a> {
    pub css_string: &'a str,
    pub error: CssParseErrorInner<'a>,
    pub location: ErrorLocationRange,
}

/// Owned version of `CssParseError`, without references.
#[derive(Debug, Clone, PartialEq)]
#[repr(C)]
pub struct CssParseErrorOwned {
    /// Source CSS snippet or line text containing the parse failure.
    pub css_string: AzString,
    /// Structured parse error variant describing what failed.
    pub error: CssParseErrorInnerOwned,
    /// Byte or line/column range where the error occurred.
    pub location: ErrorLocationRange,
}

impl CssParseError<'_> {
    #[must_use]
    pub fn to_contained(&self) -> CssParseErrorOwned {
        CssParseErrorOwned {
            css_string: self.css_string.to_string().into(),
            error: self.error.to_contained(),
            location: self.location,
        }
    }
}

impl CssParseErrorOwned {
    #[must_use]
    pub fn to_shared(&self) -> CssParseError<'_> {
        CssParseError {
            css_string: self.css_string.as_str(),
            error: self.error.to_shared(),
            location: self.location,
        }
    }
}

/// Clamps a byte offset into `s` down to the nearest UTF-8 char boundary within bounds.
///
/// Error locations hold unvalidated byte offsets reachable from public fields, so every
/// error-reporting slice must route through here to avoid panicking.
#[must_use]
fn clamp_to_char_boundary(s: &str, pos: usize) -> usize {
    let mut pos = pos.min(s.len());
    while pos > 0 && !s.is_char_boundary(pos) {
        pos -= 1;
    }
    pos
}

impl<'a> CssParseError<'a> {
    /// Returns the string between the (start, end) location
    #[must_use]
    pub fn get_error_string(&self) -> &'a str {
        let (start, end) = (
            self.location.start.original_pos,
            self.location.end.original_pos,
        );
        // `location` is public and `CssParseErrorOwned::to_shared` does not revalidate bounds,
        // so clamp start/end to valid UTF-8 char boundaries before slicing.
        let start = clamp_to_char_boundary(self.css_string, start);
        let end = clamp_to_char_boundary(self.css_string, end);
        let (start, end) = (start.min(end), start.max(end));
        self.css_string[start..end].trim()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CssParseErrorInner<'a> {
    /// A hard error in the CSS syntax
    ParseError(CssSyntaxError),
    /// Braces are not balanced properly
    UnclosedBlock,
    /// Invalid syntax, such as `#div { #div: "my-value" }`
    MalformedCss,
    /// Error parsing dynamic CSS property, such as
    /// `#div { width: {{ my_id }} /* no default case */ }`
    DynamicCssParseError(DynamicCssParseError<'a>),
    /// Error while parsing a pseudo selector (like `:aldkfja`)
    PseudoSelectorParseError(CssPseudoSelectorParseError<'a>),
    /// The path has to be either `*`, `div`, `p` or something like that
    NodeTypeTag(NodeTypeTagParseError<'a>),
    /// A certain property has an unknown key, for example: `alsdfkj: 500px` = `unknown CSS key
    /// "alsdfkj: 500px"`
    UnknownPropertyKey(&'a str, &'a str),
    /// `var()` cannot be used on multi-value shorthand properties (use per-side longhands like
    /// `margin-top` instead).
    VarOnShorthandProperty {
        key: CombinedCssPropertyType,
        value: &'a str,
    },
}

/// Wrapper for `UnknownPropertyKey` error.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct UnknownPropertyKeyError {
    pub key: AzString,
    pub value: AzString,
}

/// Wrapper for `VarOnShorthandProperty` error.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct VarOnShorthandPropertyError {
    pub key: CombinedCssPropertyType,
    pub value: AzString,
}

/// Detailed CSS parse failure discriminant explaining the exact syntax, selector, property, or dynamic expression error.
#[derive(Debug, Clone, PartialEq)]
#[repr(C, u8)]
pub enum CssParseErrorInnerOwned {
    /// Lexical or structural CSS syntax error.
    ParseError(CssSyntaxError),
    /// Missing closing brace `}` before end of CSS input.
    UnclosedBlock,
    /// CSS declaration or rule could not be parsed as valid stylesheet syntax.
    MalformedCss,
    /// Failure parsing a dynamic `var(...)` or runtime-evaluated CSS expression.
    DynamicCssParseError(DynamicCssParseErrorOwned),
    /// Failure parsing a CSS pseudo-selector (such as `:nth-child(...)`).
    PseudoSelectorParseError(CssPseudoSelectorParseErrorOwned),
    /// Invalid HTML/XML node tag name inside a CSS selector.
    NodeTypeTag(NodeTypeTagParseErrorOwned),
    /// Unrecognized CSS property name.
    UnknownPropertyKey(UnknownPropertyKeyError),
    /// CSS custom property `var(...)` used on an unsupported shorthand property.
    VarOnShorthandProperty(VarOnShorthandPropertyError),
}

impl CssParseErrorInner<'_> {
    #[must_use]
    pub fn to_contained(&self) -> CssParseErrorInnerOwned {
        match self {
            CssParseErrorInner::ParseError(e) => CssParseErrorInnerOwned::ParseError(*e),
            CssParseErrorInner::UnclosedBlock => CssParseErrorInnerOwned::UnclosedBlock,
            CssParseErrorInner::MalformedCss => CssParseErrorInnerOwned::MalformedCss,
            CssParseErrorInner::DynamicCssParseError(e) => {
                CssParseErrorInnerOwned::DynamicCssParseError(e.to_contained())
            }
            CssParseErrorInner::PseudoSelectorParseError(e) => {
                CssParseErrorInnerOwned::PseudoSelectorParseError(e.to_contained())
            }
            CssParseErrorInner::NodeTypeTag(e) => {
                CssParseErrorInnerOwned::NodeTypeTag(e.to_contained())
            }
            CssParseErrorInner::UnknownPropertyKey(a, b) => {
                CssParseErrorInnerOwned::UnknownPropertyKey(UnknownPropertyKeyError {
                    key: (*a).to_string().into(),
                    value: (*b).to_string().into(),
                })
            }
            CssParseErrorInner::VarOnShorthandProperty { key, value } => {
                CssParseErrorInnerOwned::VarOnShorthandProperty(VarOnShorthandPropertyError {
                    key: *key,
                    value: (*value).to_string().into(),
                })
            }
        }
    }
}

impl CssParseErrorInnerOwned {
    #[must_use]
    pub fn to_shared(&self) -> CssParseErrorInner<'_> {
        match self {
            Self::ParseError(e) => CssParseErrorInner::ParseError(*e),
            Self::UnclosedBlock => CssParseErrorInner::UnclosedBlock,
            Self::MalformedCss => CssParseErrorInner::MalformedCss,
            Self::DynamicCssParseError(e) => {
                CssParseErrorInner::DynamicCssParseError(e.to_shared())
            }
            Self::PseudoSelectorParseError(e) => {
                CssParseErrorInner::PseudoSelectorParseError(e.to_shared())
            }
            Self::NodeTypeTag(e) => CssParseErrorInner::NodeTypeTag(e.to_shared()),
            Self::UnknownPropertyKey(e) => {
                CssParseErrorInner::UnknownPropertyKey(e.key.as_str(), e.value.as_str())
            }
            Self::VarOnShorthandProperty(e) => CssParseErrorInner::VarOnShorthandProperty {
                key: e.key,
                value: e.value.as_str(),
            },
        }
    }
}

impl_display! { CssParseErrorInner<'a>, {
    ParseError(e) => format!("Parse Error: {:?}", e),
    UnclosedBlock => "Unclosed block",
    MalformedCss => "Malformed Css",
    DynamicCssParseError(e) => format!("{}", e),
    PseudoSelectorParseError(e) => format!("Failed to parse pseudo-selector: {}", e),
    NodeTypeTag(e) => format!("Failed to parse CSS selector path: {}", e),
    UnknownPropertyKey(k, v) => format!("Unknown CSS key: \"{}: {}\"", k, v),
    VarOnShorthandProperty { key, value } => format!(
        "Error while parsing: \"{}: {};\": var() cannot be used on shorthand properties - use `{}-top` or `{}-x` as the key instead: ",
        key, value, key, key
    ),
}}

impl From<CssSyntaxError> for CssParseErrorInner<'_> {
    fn from(e: CssSyntaxError) -> Self {
        CssParseErrorInner::ParseError(e)
    }
}

impl From<SimplecssError> for CssParseErrorInner<'_> {
    fn from(e: SimplecssError) -> Self {
        CssParseErrorInner::ParseError(CssSyntaxError::from(e))
    }
}

impl_from! { DynamicCssParseError<'a>, CssParseErrorInner::DynamicCssParseError }
impl_from! { NodeTypeTagParseError<'a>, CssParseErrorInner::NodeTypeTag }
impl_from! { CssPseudoSelectorParseError<'a>, CssParseErrorInner::PseudoSelectorParseError }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CssPseudoSelectorParseError<'a> {
    EmptyNthChild,
    UnknownSelector(&'a str, Option<&'a str>),
    InvalidNthChildPattern(&'a str),
    InvalidNthChild(ParseIntError),
}

impl From<ParseIntError> for CssPseudoSelectorParseError<'_> {
    fn from(e: ParseIntError) -> Self {
        CssPseudoSelectorParseError::InvalidNthChild(e)
    }
}

impl_display! { CssPseudoSelectorParseError<'a>, {
    EmptyNthChild => "\
        Empty :nth-child() selector - nth-child() must at least take a number, \
        a pattern (such as \"2n+3\") or the values \"even\" or \"odd\".",
    UnknownSelector(selector, value) => {
        let format_str = value
            .as_ref()
            .map_or_else(|| (*selector).to_string(), |v| format!("{selector}({v})"));
        format!("Invalid or unknown CSS pseudo-selector: ':{format_str}'")
    },
    InvalidNthChildPattern(selector) => format!(
        "Invalid pseudo-selector :{} - value has to be a \
        number, \"even\" or \"odd\" or a pattern such as \"2n+3\"", selector
    ),
    InvalidNthChild(e) => format!("Invalid :nth-child pseudo-selector: ':{}'", e),
}}

/// Wrapper for `UnknownSelector` error.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct UnknownSelectorError {
    pub selector: AzString,
    pub suggestion: OptionString,
}

/// Owned parse error returned when parsing a `css pseudo selector` CSS value fails.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C, u8)]
pub enum CssPseudoSelectorParseErrorOwned {
    /// Empty argument passed to `:nth-child(...)`.
    EmptyNthChild,
    /// Unsupported or unknown CSS pseudo-class selector.
    UnknownSelector(UnknownSelectorError),
    /// Malformed `An+B` pattern inside `:nth-child(...)`.
    InvalidNthChildPattern(AzString),
    /// Non-integer coefficient or constant inside `:nth-child(...)`.
    InvalidNthChild(crate::props::basic::error::ParseIntError),
}

impl CssPseudoSelectorParseError<'_> {
    #[must_use]
    pub fn to_contained(&self) -> CssPseudoSelectorParseErrorOwned {
        match self {
            CssPseudoSelectorParseError::EmptyNthChild => {
                CssPseudoSelectorParseErrorOwned::EmptyNthChild
            }
            CssPseudoSelectorParseError::UnknownSelector(a, b) => {
                CssPseudoSelectorParseErrorOwned::UnknownSelector(UnknownSelectorError {
                    selector: (*a).to_string().into(),
                    suggestion: b.map(|s| AzString::from(s.to_string())).into(),
                })
            }
            CssPseudoSelectorParseError::InvalidNthChildPattern(s) => {
                CssPseudoSelectorParseErrorOwned::InvalidNthChildPattern((*s).to_string().into())
            }
            CssPseudoSelectorParseError::InvalidNthChild(e) => {
                CssPseudoSelectorParseErrorOwned::InvalidNthChild(e.clone().into())
            }
        }
    }
}

impl CssPseudoSelectorParseErrorOwned {
    #[must_use]
    pub fn to_shared(&self) -> CssPseudoSelectorParseError<'_> {
        match self {
            Self::EmptyNthChild => CssPseudoSelectorParseError::EmptyNthChild,
            Self::UnknownSelector(e) => CssPseudoSelectorParseError::UnknownSelector(
                e.selector.as_str(),
                e.suggestion.as_ref().map(AzString::as_str),
            ),
            Self::InvalidNthChildPattern(s) => {
                CssPseudoSelectorParseError::InvalidNthChildPattern(s)
            }
            Self::InvalidNthChild(e) => CssPseudoSelectorParseError::InvalidNthChild(e.to_std()),
        }
    }
}

/// Error that can happen during `css_parser::parse_key_value_pair`
#[derive(Debug, Clone, PartialEq)]
pub enum DynamicCssParseError<'a> {
    /// The brace contents aren't valid, i.e. `var(asdlfkjasf)`
    InvalidBraceContents(&'a str),
    /// Unexpected value when parsing the string
    UnexpectedValue(CssParsingError<'a>),
}

impl_display! { DynamicCssParseError<'a>, {
    InvalidBraceContents(e) => format!("Invalid contents of var()/env() function: ({})", e),
    UnexpectedValue(e) => format!("{}", e),
}}

impl<'a> From<CssParsingError<'a>> for DynamicCssParseError<'a> {
    fn from(e: CssParsingError<'a>) -> Self {
        DynamicCssParseError::UnexpectedValue(e)
    }
}

/// Owned parse error returned when parsing a `dynamic css` CSS value fails.
#[derive(Debug, Clone, PartialEq)]
#[repr(C, u8)]
pub enum DynamicCssParseErrorOwned {
    /// Malformed expression inside dynamic CSS braces.
    InvalidBraceContents(AzString),
    /// Unexpected token or type encountered in dynamic CSS value.
    UnexpectedValue(CssParsingErrorOwned),
}

impl DynamicCssParseError<'_> {
    #[must_use]
    pub fn to_contained(&self) -> DynamicCssParseErrorOwned {
        match self {
            DynamicCssParseError::InvalidBraceContents(s) => {
                DynamicCssParseErrorOwned::InvalidBraceContents((*s).to_string().into())
            }
            DynamicCssParseError::UnexpectedValue(e) => {
                DynamicCssParseErrorOwned::UnexpectedValue(e.to_contained())
            }
        }
    }
}

impl DynamicCssParseErrorOwned {
    #[must_use]
    pub fn to_shared(&self) -> DynamicCssParseError<'_> {
        match self {
            Self::InvalidBraceContents(s) => DynamicCssParseError::InvalidBraceContents(s),
            Self::UnexpectedValue(e) => DynamicCssParseError::UnexpectedValue(e.to_shared()),
        }
    }
}

/// The node type a generated pseudo-element stands for.
///
/// That is `::before`, `::after` and a list item's `::marker`. CSS 2 wrote the first two with
/// one colon and browsers still take that, so both spellings arrive here.
#[must_use]
pub fn generated_pseudo_element(name: &str) -> Option<NodeTypeTag> {
    match name.trim_start_matches(':') {
        "before" => Some(NodeTypeTag::Before),
        "after" => Some(NodeTypeTag::After),
        "marker" => Some(NodeTypeTag::Marker),
        "footnote-call" => Some(NodeTypeTag::FootnoteCall),
        "footnote-marker" => Some(NodeTypeTag::FootnoteMarker),
        _ => None,
    }
}

/// What stands for `::selection` in the path of a rule while the sheet is read: a language no document can name. The
/// rule becomes one of its host that sets the `-azul-selection-*` properties ([`take_selection_mark`]).
const SELECTION_MARK: &str = "::selection";

/// Whether a pseudo-element is `::selection` (with one colon too, as browsers once took it).
fn is_selection_pseudo_element(name: &str) -> bool {
    name.trim_start_matches(':').eq_ignore_ascii_case("selection")
}

/// Takes the mark of `::selection` out of `path`, so that it names the host (`*` when there is none). Returns whether it
/// was there.
fn take_selection_mark(path: &mut CssPath) -> bool {
    let is_mark = |selector: &CssPathSelector| {
        matches!(selector, CssPathSelector::PseudoSelector(CssPathPseudoSelector::Lang(name)) if name.as_str() == SELECTION_MARK)
    };
    if !path.selectors.as_ref().iter().any(is_mark) {
        return false;
    }
    let mut host: Vec<CssPathSelector> = path.selectors.as_ref().iter().filter(|s| !is_mark(s)).cloned().collect();
    if host.last().is_none_or(is_combinator) {
        host.push(CssPathSelector::Global);
    }
    path.selectors = host.into();
    true
}

/// The property a declaration of a `::selection` rule sets on the host; `None`: selected text has no such look.
fn property_of_selection(key: &str) -> Option<&'static str> {
    match key.trim().to_ascii_lowercase().as_str() {
        "background-color" | "background" | "-azul-selection-background-color" => Some("-azul-selection-background-color"),
        "color" | "-azul-selection-color" => Some("-azul-selection-color"),
        "border-radius" | "-azul-selection-radius" => Some("-azul-selection-radius"),
        _ => None,
    }
}

const fn is_combinator(selector: &CssPathSelector) -> bool {
    matches!(
        selector,
        CssPathSelector::Children
            | CssPathSelector::DirectChildren
            | CssPathSelector::AdjacentSibling
            | CssPathSelector::GeneralSibling
    )
}

/// Appends a generated pseudo-element to a selector path (e.g. `.go:hover::after` -> `.go > ::after:hover`).
///
/// Moves host interaction-state pseudo-classes onto the generated pseudo-element node so it
/// cascades with its host's states; a bare `::before` attaches to `*`.
pub fn push_generated_pseudo_element(path: &mut Vec<CssPathSelector>, tag: NodeTypeTag) {
    let compound = path.iter().rposition(is_combinator).map_or(0, |i| i + 1);
    let mut states = Vec::new();
    let mut i = compound;
    while i < path.len() {
        let is_state = matches!(
            &path[i],
            CssPathSelector::PseudoSelector(p) if p.dynamic_state().is_some()
        );
        if is_state {
            states.push(path.remove(i));
        } else {
            i += 1;
        }
    }
    if path.len() == compound {
        path.push(CssPathSelector::Global);
    }
    path.push(CssPathSelector::DirectChildren);
    path.push(CssPathSelector::Type(tag));
    path.extend(states);
}

/// Returns the generated pseudo-element tag when `path` is a bare pseudo-element (`* > ::before`).
const fn bare_generated_pseudo_element(path: &[CssPathSelector]) -> Option<NodeTypeTag> {
    match path {
        [CssPathSelector::Global, CssPathSelector::DirectChildren, CssPathSelector::Type(tag), ..]
            if matches!(tag, NodeTypeTag::Before | NodeTypeTag::After | NodeTypeTag::Marker) =>
        {
            Some(*tag)
        }
        _ => None,
    }
}

/// "selector" contains the actual selector such as "nth-child" while "value" contains
/// an optional value - for example "nth-child(3)" would be: selector: "nth-child", value: "3".
/// # Errors
///
/// Returns an error if `selector` (with optional `value`) is not a recognized CSS pseudo-selector.
pub fn pseudo_selector_from_str<'a>(
    selector: &'a str,
    value: Option<&'a str>,
) -> Result<CssPathPseudoSelector, CssPseudoSelectorParseError<'a>> {
    match selector {
        // `:first-child` / `:last-child` (CSS Selectors 3 s6.6.5.6/7) are the
        // standard names; `:first` / `:last` are azul's short ones.
        "first" | "first-child" => Ok(CssPathPseudoSelector::First),
        "last" | "last-child" => Ok(CssPathPseudoSelector::Last),
        // Pseudo-element `::placeholder`: accepts both double- and single-colon forms.
        "placeholder" | ":placeholder" => Ok(CssPathPseudoSelector::Placeholder),
        "hover" => Ok(CssPathPseudoSelector::Hover),
        "active" => Ok(CssPathPseudoSelector::Active),
        "focus" => Ok(CssPathPseudoSelector::Focus),
        "focus-visible" => Ok(CssPathPseudoSelector::FocusVisible),
        "focus-within" => Ok(CssPathPseudoSelector::FocusWithin),
        "seat-focus" => Ok(CssPathPseudoSelector::SeatFocus),
        "dragging" => Ok(CssPathPseudoSelector::Dragging),
        "drag-over" => Ok(CssPathPseudoSelector::DragOver),
        // GTK's window state: the toplevel is not the active window.
        "backdrop" => Ok(CssPathPseudoSelector::Backdrop),
        "root" => Ok(CssPathPseudoSelector::Root),
        "nth-child" => {
            let value = value.ok_or(CssPseudoSelectorParseError::EmptyNthChild)?;
            let parsed = parse_nth_child_selector(value)?;
            Ok(CssPathPseudoSelector::NthChild(parsed))
        }
        "lang" => {
            let lang_value = value.ok_or(CssPseudoSelectorParseError::UnknownSelector(
                selector, value,
            ))?;
            // Remove quotes if present
            let lang_value = lang_value
                .trim()
                .trim_start_matches('"')
                .trim_end_matches('"')
                .trim_start_matches('\'')
                .trim_end_matches('\'')
                .trim();
            Ok(CssPathPseudoSelector::Lang(AzString::from(
                lang_value.to_string(),
            )))
        }
        _ => Err(CssPseudoSelectorParseError::UnknownSelector(
            selector, value,
        )),
    }
}

/// Parses the inner content of an attribute selector token (the text between `[` and `]`).
///
/// Returns `None` if the input is malformed (empty name, unterminated quote, etc).
#[must_use]
pub fn parse_attribute_selector(input: &str) -> Option<CssAttributeSelector> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }

    // Find the operator (the longest match wins): try the compound operators
    // first (in order), then the bare `=`, otherwise it is an existence check.
    let compound_ops: [(&str, AttributeMatchOp); 5] = [
        ("~=", AttributeMatchOp::Includes),
        ("|=", AttributeMatchOp::DashMatch),
        ("^=", AttributeMatchOp::Prefix),
        ("$=", AttributeMatchOp::Suffix),
        ("*=", AttributeMatchOp::Substring),
    ];
    let (op, op_pos): (AttributeMatchOp, Option<usize>) = compound_ops
        .iter()
        .find_map(|(pat, op)| s.find(pat).map(|i| (*op, Some(i))))
        .or_else(|| s.find('=').map(|i| (AttributeMatchOp::Eq, Some(i))))
        .unwrap_or((AttributeMatchOp::Exists, None));

    let (name, value) = match op_pos {
        None => (s, None),
        Some(i) => {
            let name = s[..i].trim();
            let op_len = if matches!(op, AttributeMatchOp::Eq) {
                1
            } else {
                2
            };
            let raw_value = s[i + op_len..].trim();
            let unquoted = strip_attribute_quotes(raw_value)?;
            (name, Some(unquoted))
        }
    };

    if name.is_empty() {
        return None;
    }
    // Reject names that contain whitespace or quotes.
    if name
        .chars()
        .any(|c| c.is_whitespace() || c == '"' || c == '\'')
    {
        return None;
    }

    Some(CssAttributeSelector {
        name: name.to_string().into(),
        op,
        value: value.map_or_else(
            || OptionString::None,
            |v| OptionString::Some(v.to_string().into()),
        ),
    })
}

/// Strips matching surrounding `"` or `'` from a value. If the value is unquoted,
/// returns it unchanged. Returns `None` if quoting is unbalanced.
fn strip_attribute_quotes(s: &str) -> Option<&str> {
    let bytes = s.as_bytes();
    if bytes.len() >= 2 {
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'"' && last == b'"') || (first == b'\'' && last == b'\'') {
            return Some(&s[1..s.len() - 1]);
        }
        if first == b'"' || first == b'\'' || last == b'"' || last == b'\'' {
            // Unbalanced quote.
            return None;
        }
    } else if bytes.len() == 1 && (bytes[0] == b'"' || bytes[0] == b'\'') {
        return None;
    }
    Some(s)
}

/// Parses the inner value of the `:nth-child` selector, including numbers and patterns.
///
/// I.e.: `"2n+3"` -> `Pattern { repeat: 2, offset: 3 }`
fn parse_nth_child_selector(
    value: &str,
) -> Result<CssNthChildSelector, CssPseudoSelectorParseError<'_>> {
    let value = value.trim();

    if value.is_empty() {
        return Err(CssPseudoSelectorParseError::EmptyNthChild);
    }

    if let Ok(number) = value.parse::<u32>() {
        return Ok(CssNthChildSelector::Number(number));
    }

    // If the value is not a number
    match value {
        "even" => Ok(CssNthChildSelector::Even),
        "odd" => Ok(CssNthChildSelector::Odd),
        _ => parse_nth_child_pattern(value),
    }
}

/// Parses the pattern between the braces of a "nth-child" (such as "2n+3").
fn parse_nth_child_pattern(
    value: &str,
) -> Result<CssNthChildSelector, CssPseudoSelectorParseError<'_>> {
    use crate::css::CssNthChildPattern;

    let value = value.trim();

    if value.is_empty() {
        return Err(CssPseudoSelectorParseError::EmptyNthChild);
    }

    // TODO: Test for "+"
    let repeat = value
        .split('n')
        .next()
        .ok_or(CssPseudoSelectorParseError::InvalidNthChildPattern(value))?
        .trim()
        .parse::<u32>()?;

    // In a "2n+3" form, the first .next() yields the "2n", the second .next() yields the "3"
    let mut offset_iterator = value.split('+');

    // has to succeed, since the string is verified to not be empty
    offset_iterator.next().unwrap();

    let offset = match offset_iterator.next() {
        Some(offset_string) => {
            let offset_string = offset_string.trim();
            if offset_string.is_empty() {
                return Err(CssPseudoSelectorParseError::InvalidNthChildPattern(value));
            }
            offset_string.parse::<u32>()?
        }
        None => 0,
    };

    Ok(CssNthChildSelector::Pattern(CssNthChildPattern {
        pattern_repeat: repeat,
        offset,
    }))
}

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(C)]
pub struct ErrorLocation {
    pub original_pos: usize,
}

/// FFI-safe replacement for `(ErrorLocation, ErrorLocation)` tuple.
/// Represents a range (start..end) in the source text.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(C)]
pub struct ErrorLocationRange {
    pub start: ErrorLocation,
    pub end: ErrorLocation,
}

impl ErrorLocation {
    /// Given an error location, returns the (line, column)
    #[must_use]
    pub fn get_line_column_from_error(&self, css_string: &str) -> (usize, usize) {
        // `original_pos` is public and equals `css_string.len()` at `Token::EndOfStream`,
        // so clamp `original_pos - 1` to a valid char boundary before slicing.
        let error_location =
            clamp_to_char_boundary(css_string, self.original_pos.saturating_sub(1));
        let (mut line_number, mut total_characters) = (0, 0);

        for line in css_string[0..error_location].lines() {
            line_number += 1;
            total_characters += line.chars().count();
        }

        // Rust doesn't count "\n" as a character, so we have to add the line number count on top
        let total_characters = total_characters + line_number;
        let column_pos = error_location - total_characters.saturating_sub(2);

        (line_number, column_pos)
    }
}

impl fmt::Display for CssParseError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let start_location = self
            .location
            .start
            .get_line_column_from_error(self.css_string);
        let end_location = self
            .location
            .end
            .get_line_column_from_error(self.css_string);
        write!(
            f,
            "    start: line {}:{}\r\n    end: line {}:{}\r\n    text: \"{}\"\r\n    reason: {}",
            start_location.0,
            start_location.1,
            end_location.0,
            end_location.1,
            self.get_error_string(),
            self.error,
        )
    }
}

/// Parses a CSS string into a [`Css`] value and a list of recoverable warnings.
///
/// Never panics. Syntax errors and unsupported properties are collected as
/// [`CssParseWarnMsg`] items rather than causing a hard failure, so the caller
/// always receives a (possibly empty) stylesheet.
#[must_use]
pub fn new_from_str(css_string: &str) -> (Css, Vec<CssParseWarnMsg<'_>>) {
    // Single tokenizer pass; `@keyframes` uses native `AtRule("keyframes")` stop-collection mode
    // between `{` and `}` (enclosing conditions do not gate keyframes yet).
    let mut keyframes: Vec<crate::css::Keyframes> = Vec::new();
    // One room for all segments: `--><!--` between two rules gives no new one.
    let mut room = RuleRoom::of(css_string.len(), &ContentLimits::standard());
    let segments = top_level_rule_segments(css_string);
    if segments.len() == 1 && segments[0] == (0, css_string.len()) {
        // No CDO / CDC: the whole sheet in one pass, exactly as before.
        let mut tokenizer = Tokenizer::new(css_string);
        let (rules, warnings) =
            new_from_str_inner(css_string, &mut tokenizer, &mut keyframes, &mut room);
        return (
            Css {
                rules: rules.into(),
                keyframes: keyframes.into(),
            },
            warnings,
        );
    }
    // The sheet between its top-level CDO / CDC tokens, one run of rules at a
    // time. A bounded tokenizer keeps every position (and so every warning)
    // absolute in `css_string`.
    let mut rules = Vec::new();
    let mut warnings = Vec::new();
    for (start, end) in segments {
        // `Tokenizer::new_bound` asserts a non-empty range.
        if start >= end || css_string[start..end].trim().is_empty() {
            continue;
        }
        let mut tokenizer = Tokenizer::new_bound(css_string, start, end);
        let (r, w) = new_from_str_inner(css_string, &mut tokenizer, &mut keyframes, &mut room);
        rules.extend(r);
        warnings.extend(w);
    }
    (
        Css {
            rules: rules.into(),
            keyframes: keyframes.into(),
        },
        warnings,
    )
}

/// Returns byte ranges of `css` between top-level CDO (`<!--`) and CDC (`-->`) tokens, or `[(0, len)]` if none.
///
/// Per CSS Syntax 3 section 5.4.1, top-level CDO/CDC tokens are ignored while occurrences inside
/// blocks, comments, or strings stay untouched.
fn top_level_rule_segments(css: &str) -> Vec<(usize, usize)> {
    let bytes = css.as_bytes();
    let mut segments = Vec::new();
    let mut segment_start = 0;
    let mut depth = 0_usize;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                // A comment runs to the next `*/` (or the end of the sheet).
                i = css[i + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |p| i + 2 + p + 2);
                continue;
            }
            quote @ (b'"' | b'\'') => {
                // A string runs to its closing quote, a backslash escaping
                // the next byte, or to the end of the line (an unclosed
                // string ends there, CSS Syntax 3 4.3.5).
                i += 1;
                while i < bytes.len() && bytes[i] != quote && bytes[i] != b'\n' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i += 1;
                continue;
            }
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            b'<' if depth == 0 && css[i..].starts_with("<!--") => {
                segments.push((segment_start, i));
                i += 4;
                segment_start = i;
                continue;
            }
            b'-' if depth == 0 && css[i..].starts_with("-->") => {
                segments.push((segment_start, i));
                i += 3;
                segment_start = i;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    segments.push((segment_start.min(bytes.len()), bytes.len()));
    segments
}

/// Maps a keyframe stop selector to permille (`from` = 0, `to` = 1000, `<number>%` in
/// `0..=100` = rounded tenths), returning `None` for unknown selectors.
fn stop_selector_permille(sel: &str) -> Option<u16> {
    match sel {
        "from" => Some(0),
        "to" => Some(1000),
        s => s.strip_suffix('%').and_then(|n| {
            n.trim().parse::<f32>().ok().and_then(|pct| {
                if (0.0..=100.0).contains(&pct) {
                    // Range-guarded above: 0.0..=100.0 * 10 rounds into 0..=1000.
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    Some((pct * 10.0).round() as u16)
                } else {
                    None
                }
            })
        }),
    }
}

/// Returns the location of where the parser is currently in the document
fn get_error_location(tokenizer: &Tokenizer<'_>) -> ErrorLocation {
    ErrorLocation {
        original_pos: tokenizer.pos(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CssPathParseError<'a> {
    EmptyPath,
    /// Invalid item encountered in string (for example a "{", "}")
    InvalidTokenEncountered(&'a str),
    UnexpectedEndOfStream(&'a str),
    SyntaxError(CssSyntaxError),
    /// The path has to be either `*`, `div`, `p` or something like that
    NodeTypeTag(NodeTypeTagParseError<'a>),
    /// Error while parsing a pseudo selector (like `:aldkfja`)
    PseudoSelectorParseError(CssPseudoSelectorParseError<'a>),
}

impl_from! { NodeTypeTagParseError<'a>, CssPathParseError::NodeTypeTag }
impl_from! { CssPseudoSelectorParseError<'a>, CssPathParseError::PseudoSelectorParseError }

impl From<CssSyntaxError> for CssPathParseError<'_> {
    fn from(e: CssSyntaxError) -> Self {
        CssPathParseError::SyntaxError(e)
    }
}

impl From<SimplecssError> for CssPathParseError<'_> {
    fn from(e: SimplecssError) -> Self {
        CssPathParseError::SyntaxError(CssSyntaxError::from(e))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CssPathParseErrorOwned {
    EmptyPath,
    InvalidTokenEncountered(AzString),
    UnexpectedEndOfStream(AzString),
    SyntaxError(CssSyntaxError),
    NodeTypeTag(NodeTypeTagParseErrorOwned),
    PseudoSelectorParseError(CssPseudoSelectorParseErrorOwned),
}

impl CssPathParseError<'_> {
    #[must_use]
    pub fn to_contained(&self) -> CssPathParseErrorOwned {
        match self {
            CssPathParseError::EmptyPath => CssPathParseErrorOwned::EmptyPath,
            CssPathParseError::InvalidTokenEncountered(s) => {
                CssPathParseErrorOwned::InvalidTokenEncountered((*s).to_string().into())
            }
            CssPathParseError::UnexpectedEndOfStream(s) => {
                CssPathParseErrorOwned::UnexpectedEndOfStream((*s).to_string().into())
            }
            CssPathParseError::SyntaxError(e) => CssPathParseErrorOwned::SyntaxError(*e),
            CssPathParseError::NodeTypeTag(e) => {
                CssPathParseErrorOwned::NodeTypeTag(e.to_contained())
            }
            CssPathParseError::PseudoSelectorParseError(e) => {
                CssPathParseErrorOwned::PseudoSelectorParseError(e.to_contained())
            }
        }
    }
}

impl CssPathParseErrorOwned {
    #[must_use]
    pub fn to_shared(&self) -> CssPathParseError<'_> {
        match self {
            Self::EmptyPath => CssPathParseError::EmptyPath,
            Self::InvalidTokenEncountered(s) => CssPathParseError::InvalidTokenEncountered(s),
            Self::UnexpectedEndOfStream(s) => CssPathParseError::UnexpectedEndOfStream(s),
            Self::SyntaxError(e) => CssPathParseError::SyntaxError(*e),
            Self::NodeTypeTag(e) => CssPathParseError::NodeTypeTag(e.to_shared()),
            Self::PseudoSelectorParseError(e) => {
                CssPathParseError::PseudoSelectorParseError(e.to_shared())
            }
        }
    }
}

/// Parses a CSS path from a string (no commas allowed).
///
/// ```rust
/// # extern crate azul_css;
/// # use azul_css::parser2::parse_css_path;
/// # use azul_css::css::{
/// #     CssPathSelector::*, CssPathPseudoSelector::*, CssPath,
/// #     NodeTypeTag::*, CssNthChildSelector::*
/// # };
///
/// assert_eq!(
///     parse_css_path("* div #my_id > .class:nth-child(2)"),
///     Ok(CssPath {
///         selectors: vec![
///             Global,
///             Type(Div),
///             Children,
///             Id("my_id".to_string().into()),
///             DirectChildren,
///             Class("class".to_string().into()),
///             PseudoSelector(NthChild(Number(2))),
///         ]
///         .into()
///     })
/// );
/// ```
/// # Errors
///
/// Returns an error if `input` is not a valid CSS `css-path` value.
pub fn parse_css_path(input: &str) -> Result<CssPath, CssPathParseError<'_>> {
    use azul_simplecss::{Combinator, Token};

    let input = input.trim();
    if input.is_empty() {
        return Err(CssPathParseError::EmptyPath);
    }

    let mut tokenizer = Tokenizer::new(input);
    let mut selectors = Vec::new();

    loop {
        let token = tokenizer.parse_next()?;
        match token {
            Token::UniversalSelector => {
                selectors.push(CssPathSelector::Global);
            }
            Token::TypeSelector(div_type) => match NodeTypeTag::from_str(div_type) {
                // Unknown type selectors invalidate the entire path (Selectors L4) rather than
                // leaving a dangling combinator.
                Ok(nt) => selectors.push(CssPathSelector::Type(nt)),
                Err(e) => return Err(CssPathParseError::NodeTypeTag(e)),
            },
            Token::IdSelector(id) => {
                selectors.push(CssPathSelector::Id(id.to_string().into()));
            }
            Token::ClassSelector(class) => {
                selectors.push(CssPathSelector::Class(class.to_string().into()));
            }
            Token::Combinator(Combinator::GreaterThan) => {
                selectors.push(CssPathSelector::DirectChildren);
            }
            Token::Combinator(Combinator::Space) => {
                selectors.push(CssPathSelector::Children);
            }
            Token::Combinator(Combinator::Plus) => {
                selectors.push(CssPathSelector::AdjacentSibling);
            }
            Token::Combinator(Combinator::Tilde) => {
                selectors.push(CssPathSelector::GeneralSibling);
            }
            Token::PseudoClass { selector, value } | Token::DoublePseudoClass { selector, value } => {
                match generated_pseudo_element(selector).filter(|_| value.is_none()) {
                    Some(tag) => push_generated_pseudo_element(&mut selectors, tag),
                    None => selectors.push(CssPathSelector::PseudoSelector(
                        pseudo_selector_from_str(selector, value)?,
                    )),
                }
            }
            Token::EndOfStream => {
                break;
            }
            _ => {
                return Err(CssPathParseError::InvalidTokenEncountered(input));
            }
        }
    }

    if selectors.is_empty() {
        Err(CssPathParseError::EmptyPath)
    } else {
        Ok(CssPath {
            selectors: selectors.into(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnparsedCssRuleBlock<'a> {
    /// The css path (full selector) of the style ruleset
    pub path: CssPath,
    /// `"justify-content" => "center"`, one value per property. Keyed by name, so read
    /// declarations in source order via [`UnparsedCssRuleBlock::in_source_order`].
    pub declarations: BTreeMap<&'a str, (&'a str, ErrorLocationRange)>,
    /// Conditions from enclosing @-rules (@media, @lang, etc.)
    pub conditions: Vec<DynamicSelector>,
}

/// Owned version of `UnparsedCssRuleBlock`, with `BTreeMap` of Strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnparsedCssRuleBlockOwned {
    pub path: CssPath,
    pub declarations: BTreeMap<String, (String, ErrorLocationRange)>,
    pub conditions: Vec<DynamicSelector>,
}

impl<'a> UnparsedCssRuleBlock<'a> {
    /// Returns declarations in source order (sorted by source byte offset).
    ///
    /// Preserving source order ensures later declarations override earlier ones across
    /// shorthand/longhand pairs during cascade.
    #[must_use]
    pub fn in_source_order(&self) -> Vec<(&'a str, &'a str, ErrorLocationRange)> {
        let mut declarations: Vec<_> = self
            .declarations
            .iter()
            .map(|(key, (value, location))| (*key, *value, *location))
            .collect();
        declarations.sort_by_key(|(_, _, location)| *location);
        declarations
    }

    #[must_use]
    pub fn to_contained(&self) -> UnparsedCssRuleBlockOwned {
        UnparsedCssRuleBlockOwned {
            path: self.path.clone(),
            declarations: self
                .declarations
                .iter()
                .map(|(k, (v, loc))| ((*k).to_string(), ((*v).to_string(), *loc)))
                .collect(),
            conditions: self.conditions.clone(),
        }
    }
}

impl UnparsedCssRuleBlockOwned {
    #[must_use]
    pub fn to_shared(&self) -> UnparsedCssRuleBlock<'_> {
        UnparsedCssRuleBlock {
            path: self.path.clone(),
            declarations: self
                .declarations
                .iter()
                .map(|(k, (v, loc))| (k.as_str(), (v.as_str(), *loc)))
                .collect(),
            conditions: self.conditions.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CssParseWarnMsg<'a> {
    pub warning: CssParseWarnMsgInner<'a>,
    pub location: ErrorLocationRange,
}

/// Owned version of `CssParseWarnMsg`, where warning is the owned type.
#[derive(Debug, Clone, PartialEq)]
pub struct CssParseWarnMsgOwned {
    pub warning: CssParseWarnMsgInnerOwned,
    pub location: ErrorLocationRange,
}

impl CssParseWarnMsg<'_> {
    #[must_use]
    pub fn to_contained(&self) -> CssParseWarnMsgOwned {
        CssParseWarnMsgOwned {
            warning: self.warning.to_contained(),
            location: self.location,
        }
    }
}

impl CssParseWarnMsgOwned {
    #[must_use]
    pub fn to_shared(&self) -> CssParseWarnMsg<'_> {
        CssParseWarnMsg {
            warning: self.warning.to_shared(),
            location: self.location,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CssParseWarnMsgInner<'a> {
    /// Key "blah" isn't (yet) supported, so the parser didn't attempt to parse the value at all
    UnsupportedKeyValuePair { key: &'a str, value: &'a str },
    /// A CSS parse error that was encountered but recovered from
    ParseError(CssParseErrorInner<'a>),
    /// A rule was skipped due to an error
    SkippedRule {
        selector: Option<&'a str>,
        error: CssParseErrorInner<'a>,
    },
    /// A declaration was skipped due to an error
    SkippedDeclaration {
        key: &'a str,
        value: &'a str,
        error: CssParseErrorInner<'a>,
    },
    /// Malformed block structure (mismatched braces, etc.)
    MalformedStructure { message: &'a str },
    /// A `var()` that declares no fallback (design gap 1: every `var()`
    /// must). Kept - it resolves to the property's initial value wherever
    /// its variable is undefined - but a mistyped name then fails silently.
    VarWithoutFallback { key: &'a str, value: &'a str },
    /// A `box-shadow` list of `count` shadows, more than the
    /// `MAX_BOX_SHADOWS` a node keeps: the first ones (the ones painted on
    /// top) are kept, the rest is dropped.
    TooManyShadows {
        key: &'a str,
        value: &'a str,
        count: usize,
    },
    /// A `font-variation-settings` value that writes `count` distinct axis tags, more than the
    /// `MAX_VARIATION_AXES` a node keeps: the first ones are kept, the rest is dropped.
    TooManyVariationAxes { key: &'a str, count: usize },
    /// A `font-feature-settings` value that writes `count` distinct feature tags, more than the
    /// `MAX_FONT_FEATURES` a node keeps: the first ones are kept, the rest is dropped.
    TooManyFontFeatures { key: &'a str, count: usize },
    /// A value that writes a length past the engine's limit
    /// ([`MAX_LENGTH_PX`](crate::props::basic::pixel::MAX_LENGTH_PX)): it is held at the limit.
    /// Said for the first such declaration of a style sheet.
    LengthOverLimit { key: &'a str, value: &'a str },
}

#[derive(Debug, Clone, PartialEq)]
pub enum CssParseWarnMsgInnerOwned {
    UnsupportedKeyValuePair {
        key: String,
        value: String,
    },
    ParseError(CssParseErrorInnerOwned),
    SkippedRule {
        selector: Option<String>,
        error: CssParseErrorInnerOwned,
    },
    SkippedDeclaration {
        key: String,
        value: String,
        error: CssParseErrorInnerOwned,
    },
    MalformedStructure {
        message: String,
    },
    VarWithoutFallback {
        key: String,
        value: String,
    },
    TooManyShadows {
        key: String,
        value: String,
        count: usize,
    },
    TooManyVariationAxes {
        key: String,
        count: usize,
    },
    TooManyFontFeatures {
        key: String,
        count: usize,
    },
    LengthOverLimit {
        key: String,
        value: String,
    },
}

impl CssParseWarnMsgInner<'_> {
    #[must_use]
    pub fn to_contained(&self) -> CssParseWarnMsgInnerOwned {
        match self {
            Self::UnsupportedKeyValuePair { key, value } => {
                CssParseWarnMsgInnerOwned::UnsupportedKeyValuePair {
                    key: (*key).to_string(),
                    value: (*value).to_string(),
                }
            }
            Self::ParseError(e) => CssParseWarnMsgInnerOwned::ParseError(e.to_contained()),
            Self::SkippedRule { selector, error } => CssParseWarnMsgInnerOwned::SkippedRule {
                selector: selector.map(std::string::ToString::to_string),
                error: error.to_contained(),
            },
            Self::SkippedDeclaration { key, value, error } => {
                CssParseWarnMsgInnerOwned::SkippedDeclaration {
                    key: (*key).to_string(),
                    value: (*value).to_string(),
                    error: error.to_contained(),
                }
            }
            Self::MalformedStructure { message } => CssParseWarnMsgInnerOwned::MalformedStructure {
                message: (*message).to_string(),
            },
            Self::VarWithoutFallback { key, value } => {
                CssParseWarnMsgInnerOwned::VarWithoutFallback {
                    key: (*key).to_string(),
                    value: (*value).to_string(),
                }
            }
            Self::TooManyShadows { key, value, count } => {
                CssParseWarnMsgInnerOwned::TooManyShadows {
                    key: (*key).to_string(),
                    value: (*value).to_string(),
                    count: *count,
                }
            }
            Self::TooManyVariationAxes { key, count } => {
                CssParseWarnMsgInnerOwned::TooManyVariationAxes {
                    key: (*key).to_string(),
                    count: *count,
                }
            }
            Self::TooManyFontFeatures { key, count } => {
                CssParseWarnMsgInnerOwned::TooManyFontFeatures {
                    key: (*key).to_string(),
                    count: *count,
                }
            }
            Self::LengthOverLimit { key, value } => CssParseWarnMsgInnerOwned::LengthOverLimit {
                key: (*key).to_string(),
                value: (*value).to_string(),
            },
        }
    }
}

impl CssParseWarnMsgInnerOwned {
    #[must_use]
    pub fn to_shared(&self) -> CssParseWarnMsgInner<'_> {
        match self {
            Self::UnsupportedKeyValuePair { key, value } => {
                CssParseWarnMsgInner::UnsupportedKeyValuePair { key, value }
            }
            Self::ParseError(e) => CssParseWarnMsgInner::ParseError(e.to_shared()),
            Self::SkippedRule { selector, error } => CssParseWarnMsgInner::SkippedRule {
                selector: selector.as_deref(),
                error: error.to_shared(),
            },
            Self::SkippedDeclaration { key, value, error } => {
                CssParseWarnMsgInner::SkippedDeclaration {
                    key,
                    value,
                    error: error.to_shared(),
                }
            }
            Self::MalformedStructure { message } => {
                CssParseWarnMsgInner::MalformedStructure { message }
            }
            Self::VarWithoutFallback { key, value } => {
                CssParseWarnMsgInner::VarWithoutFallback { key, value }
            }
            Self::TooManyShadows { key, value, count } => CssParseWarnMsgInner::TooManyShadows {
                key,
                value,
                count: *count,
            },
            Self::TooManyVariationAxes { key, count } => {
                CssParseWarnMsgInner::TooManyVariationAxes { key, count: *count }
            }
            Self::TooManyFontFeatures { key, count } => {
                CssParseWarnMsgInner::TooManyFontFeatures { key, count: *count }
            }
            Self::LengthOverLimit { key, value } => CssParseWarnMsgInner::LengthOverLimit { key, value },
        }
    }
}

impl_display! { CssParseWarnMsgInner<'a>, {
    UnsupportedKeyValuePair { key, value } => format!("Unsupported CSS property: \"{}: {}\"", key, value),
    ParseError(e) => format!("Parse error (recoverable): {}", e),
    SkippedRule { selector, error } => {
        let sel = selector.unwrap_or("unknown");
        format!("Skipped rule for selector '{sel}': {error}")
    },
    SkippedDeclaration { key, value, error } => format!("Skipped declaration '{}:{}': {}", key, value, error),
    MalformedStructure { message } => format!("Malformed CSS structure: {}", message),
    VarWithoutFallback { key, value } => format!("'{}: {}' reads a variable without a fallback: where it is undefined the property takes its initial value; write var(--name, <fallback>)", key, value),
    TooManyShadows { key, value, count } => format!("'{}: {}' lists {} shadows: a node keeps the first {}, the rest is dropped", key, value, count, crate::props::style::box_shadow::MAX_BOX_SHADOWS),
    TooManyVariationAxes { key, count } => format!("'{}' lists {} axes: a node keeps the first {}, the rest is dropped", key, count, crate::props::basic::font_variation::MAX_VARIATION_AXES),
    TooManyFontFeatures { key, count } => format!("'{}' lists {} features: a node keeps the first {}, the rest is dropped", key, count, crate::props::basic::font::MAX_FONT_FEATURES),
    LengthOverLimit { key, value } => format!("'{}: {}' is longer than a length may be: it is held at {} px", key, shown_value(value), crate::props::basic::pixel::MAX_LENGTH_PX),
}}

/// Parses @media conditions from the content following "@media"
/// Returns a list of `DynamicSelectors` for the conditions
fn parse_media_conditions(content: &str) -> Vec<DynamicSelector> {
    let mut conditions = Vec::new();
    let content = content.trim();

    // Handle simple media types: "screen", "print", "all"
    if content.eq_ignore_ascii_case("screen") {
        conditions.push(DynamicSelector::Media(MediaType::Screen));
        return conditions;
    }
    if content.eq_ignore_ascii_case("print") {
        conditions.push(DynamicSelector::Media(MediaType::Print));
        return conditions;
    }
    if content.eq_ignore_ascii_case("all") {
        conditions.push(DynamicSelector::Media(MediaType::All));
        return conditions;
    }

    // Parse more complex media queries like "(min-width: 800px)" or "screen and (max-width: 600px)"
    // Split by "and" for compound queries
    for part in content.split(" and ") {
        let part = part.trim();

        // Skip media type keywords in compound queries
        if part.eq_ignore_ascii_case("screen")
            || part.eq_ignore_ascii_case("print")
            || part.eq_ignore_ascii_case("all")
        {
            if part.eq_ignore_ascii_case("screen") {
                conditions.push(DynamicSelector::Media(MediaType::Screen));
            } else if part.eq_ignore_ascii_case("print") {
                conditions.push(DynamicSelector::Media(MediaType::Print));
            } else if part.eq_ignore_ascii_case("all") {
                conditions.push(DynamicSelector::Media(MediaType::All));
            }
            continue;
        }

        // Parse parenthesized conditions like "(min-width: 800px)"
        if let Some(inner) = part.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
            if let Some(selector) = parse_media_feature(inner) {
                conditions.push(selector);
            }
        }
    }

    conditions
}

/// Parses a single media feature like "min-width: 800px"
fn parse_media_feature(feature: &str) -> Option<DynamicSelector> {
    let parts: Vec<&str> = feature.splitn(2, ':').collect();
    if parts.len() != 2 {
        // Handle features without values like "orientation: portrait"
        return None;
    }

    let key = parts[0].trim();
    let value = parts[1].trim();

    match key.to_lowercase().as_str() {
        "min-width" => {
            if let Some(px) = parse_px_value(value) {
                return Some(DynamicSelector::ViewportWidth(MinMaxRange::new(
                    Some(px),
                    None,
                )));
            }
        }
        "max-width" => {
            if let Some(px) = parse_px_value(value) {
                return Some(DynamicSelector::ViewportWidth(MinMaxRange::new(
                    None,
                    Some(px),
                )));
            }
        }
        "min-height" => {
            if let Some(px) = parse_px_value(value) {
                return Some(DynamicSelector::ViewportHeight(MinMaxRange::new(
                    Some(px),
                    None,
                )));
            }
        }
        "max-height" => {
            if let Some(px) = parse_px_value(value) {
                return Some(DynamicSelector::ViewportHeight(MinMaxRange::new(
                    None,
                    Some(px),
                )));
            }
        }
        "orientation" => {
            if value.eq_ignore_ascii_case("portrait") {
                return Some(DynamicSelector::Orientation(OrientationType::Portrait));
            } else if value.eq_ignore_ascii_case("landscape") {
                return Some(DynamicSelector::Orientation(OrientationType::Landscape));
            }
        }
        "prefers-color-scheme" => {
            if value.eq_ignore_ascii_case("dark") {
                return Some(DynamicSelector::Mode(crate::dynamic_selector::ModeCondition::Dark));
            } else if value.eq_ignore_ascii_case("light") {
                return Some(DynamicSelector::Mode(crate::dynamic_selector::ModeCondition::Light));
            }
        }
        "prefers-reduced-motion" => {
            if value.eq_ignore_ascii_case("reduce") {
                return Some(DynamicSelector::PrefersReducedMotion(BoolCondition::True));
            } else if value.eq_ignore_ascii_case("no-preference") {
                return Some(DynamicSelector::PrefersReducedMotion(BoolCondition::False));
            }
        }
        "prefers-contrast" | "prefers-high-contrast" => {
            return parse_contrast_feature(key, value);
        }
        "aspect-ratio" => {
            if let Some(ratio) = parse_ratio_value(value) {
                return Some(DynamicSelector::AspectRatio(MinMaxRange::new(
                    Some(ratio),
                    Some(ratio),
                )));
            }
        }
        "min-aspect-ratio" => {
            if let Some(ratio) = parse_ratio_value(value) {
                return Some(DynamicSelector::AspectRatio(MinMaxRange::new(
                    Some(ratio),
                    None,
                )));
            }
        }
        "max-aspect-ratio" => {
            if let Some(ratio) = parse_ratio_value(value) {
                return Some(DynamicSelector::AspectRatio(MinMaxRange::new(
                    None,
                    Some(ratio),
                )));
            }
        }
        // `forced-colors`, `prefers-reduced-transparency`, `inverted-colors`,
        // `min-text-scale`, `prefers-bold-text`, ...: the accessibility preferences
        other => {
            return crate::accessibility::AccessibilityCondition::from_media_feature(other, value)
                .map(DynamicSelector::Accessibility);
        }
    }

    None
}

/// `prefers-contrast: <value>`: `more` / `high` (the older `PrefersHighContrast` selector), the
/// `no-preference` that undoes it, and `less` / `custom` (the accessibility conditions).
fn parse_contrast_feature(key: &str, value: &str) -> Option<DynamicSelector> {
    if value.eq_ignore_ascii_case("more")
        || value.eq_ignore_ascii_case("high")
        || value.eq_ignore_ascii_case("active")
    {
        Some(DynamicSelector::PrefersHighContrast(BoolCondition::True))
    } else if value.eq_ignore_ascii_case("no-preference") || value.eq_ignore_ascii_case("none") {
        Some(DynamicSelector::PrefersHighContrast(BoolCondition::False))
    } else {
        crate::accessibility::AccessibilityCondition::from_media_feature(key, value)
            .map(DynamicSelector::Accessibility)
    }
}

/// Parses a pixel value like "800px" and returns the numeric value
fn parse_px_value(value: &str) -> Option<f32> {
    let value = value.trim();
    value
        .strip_suffix("px")
        .map_or_else(
            // Try parsing as a bare number
            || value.parse::<f32>().ok(),
            |num_str| num_str.trim().parse::<f32>().ok(),
        )
        // Reject non-finite `f32::parse` values ("NaN", "inf", "infinity"): CSS numbers disallow
        // them and `MinMaxRange` reserves `NaN` as its "no bound" sentinel.
        .filter(|v| v.is_finite())
}

/// Parses a ratio value like "16/9" or "1.777" and returns it as f32
fn parse_ratio_value(value: &str) -> Option<f32> {
    let value = value.trim();
    if let Some((num, den)) = value.split_once('/') {
        let num: f32 = num.trim().parse().ok()?;
        let den: f32 = den.trim().parse().ok()?;
        if den == 0.0 {
            return None;
        }
        // Same NaN-sentinel hazard as parse_px_value: "inf/inf" and "1/NaN" both parse,
        // and a NaN ratio reads back out of MinMaxRange as "no bound".
        Some(num / den).filter(|r| r.is_finite())
    } else {
        value.parse::<f32>().ok().filter(|r| r.is_finite())
    }
}

/// Parses @container conditions from the content following "@container"
/// Format: @container (min-width: 400px) or @container sidebar (min-width: 400px)
fn parse_container_conditions(content: &str) -> Vec<DynamicSelector> {
    let mut conditions = Vec::new();
    let content = content.trim();

    // Check if there's a container name before the parenthesized condition
    // e.g., "sidebar (min-width: 400px)" or just "(min-width: 400px)"
    let (name_part, query_part) = if content.starts_with('(') {
        (None, content)
    } else if let Some(paren_idx) = content.find('(') {
        let name = content[..paren_idx].trim();
        if name.is_empty() {
            (None, content)
        } else {
            (Some(name), &content[paren_idx..])
        }
    } else {
        // No parentheses - might be just a container name
        if !content.is_empty() {
            conditions.push(DynamicSelector::ContainerName(AzString::from(
                content.to_string(),
            )));
        }
        return conditions;
    };

    if let Some(name) = name_part {
        conditions.push(DynamicSelector::ContainerName(AzString::from(
            name.to_string(),
        )));
    }

    // Parse the parenthesized query parts
    for part in query_part.split(" and ") {
        let part = part.trim();
        if let Some(inner) = part.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
            if let Some(selector) = parse_container_feature(inner) {
                conditions.push(selector);
            }
        }
    }

    conditions
}

/// Parses a single container query feature like "min-width: 400px"
fn parse_container_feature(feature: &str) -> Option<DynamicSelector> {
    let (key, value) = feature.split_once(':')?;
    let key = key.trim();
    let value = value.trim();

    match key.to_lowercase().as_str() {
        "min-width" => parse_px_value(value)
            .map(|px| DynamicSelector::ContainerWidth(MinMaxRange::new(Some(px), None))),
        "max-width" => parse_px_value(value)
            .map(|px| DynamicSelector::ContainerWidth(MinMaxRange::new(None, Some(px)))),
        "min-height" => parse_px_value(value)
            .map(|px| DynamicSelector::ContainerHeight(MinMaxRange::new(Some(px), None))),
        "max-height" => parse_px_value(value)
            .map(|px| DynamicSelector::ContainerHeight(MinMaxRange::new(None, Some(px)))),
        "aspect-ratio" => parse_ratio_value(value)
            .map(|r| DynamicSelector::AspectRatio(MinMaxRange::new(Some(r), Some(r)))),
        "min-aspect-ratio" => parse_ratio_value(value)
            .map(|r| DynamicSelector::AspectRatio(MinMaxRange::new(Some(r), None))),
        "max-aspect-ratio" => parse_ratio_value(value)
            .map(|r| DynamicSelector::AspectRatio(MinMaxRange::new(None, Some(r)))),
        _ => None,
    }
}

/// Parses a `@theme` condition (`@theme(dark)` / `@theme dark` for color scheme, or an app
/// theme name via [`DynamicSelector::from_theme_block_name`]).
fn parse_theme_condition(content: &str) -> Option<DynamicSelector> {
    let content = content.trim();
    let inner = content
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(content)
        .trim();
    let inner = inner
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| inner.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(inner)
        .trim();

    DynamicSelector::from_theme_block_name(inner)
}

/// Parses @lang condition from the content following "@lang"
/// Format: @lang("de-DE") or @lang(de-DE)
fn parse_lang_condition(content: &str) -> Option<DynamicSelector> {
    let content = content.trim();

    // Remove parentheses and quotes
    let lang = content
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(content)
        .trim();

    let lang = lang
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| lang.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(lang)
        .trim();

    if lang.is_empty() {
        return None;
    }

    // Use Prefix matching by default (e.g., "de" matches "de-DE", "de-AT")
    Some(DynamicSelector::Language(LanguageCondition::Prefix(
        AzString::from(lang.to_string()),
    )))
}

/// Parses a CSS string (single-threaded) into rule blocks and recoverable warnings.
// Caps CSS nesting depth so adversarial input (`div{` x 10_000) stays linear instead of cloning
// O(depth^2) ancestor paths.
const MAX_NESTING_DEPTH: usize = 1024;

/// What the author of a sheet reads whose rules multiply beyond [`ContentLimits::css_parts`].
const TOO_MANY_RULES: &str =
    "the rules inside each other multiply to too many selectors, this one is skipped";

#[allow(clippy::too_many_lines, clippy::cognitive_complexity)] // large but cohesive: single-purpose
                                                               // CSS parser/formatter/dispatch
                                                               // table (one branch per
                                                               // property/variant)
fn new_from_str_inner<'a>(
    css_string: &'a str,
    tokenizer: &mut Tokenizer<'a>,
    keyframes_out: &mut Vec<crate::css::Keyframes>,
    room: &mut RuleRoom,
) -> (Vec<CssRuleBlock>, Vec<CssParseWarnMsg<'a>>) {
    use azul_simplecss::{Combinator, Token};

    // Stack entry for nested selectors: accumulated parent paths + the current
    // declarations at this nesting level.
    struct NestingLevel<'a> {
        paths: Vec<Vec<CssPathSelector>>,
        /// The parts of all `paths` together.
        parts: usize,
        declarations: BTreeMap<&'a str, (&'a str, ErrorLocationRange)>,
        depth: usize,
        /// The rule's selector list contained an invalid selector (or an ancestor
        /// rule's did), or there was no room for its selectors ([`RuleRoom`]): its
        /// declarations and every nested rule are dropped.
        invalid: bool,
    }

    // Helper: get parent paths from nesting stack (if any)
    fn get_parent_paths(nesting_stack: &[NestingLevel<'_>]) -> Vec<Vec<CssPathSelector>> {
        nesting_stack
            .last()
            .map_or_else(Vec::new, |parent| parent.paths.clone())
    }

    // Helper: combine parent path with child selector for nesting
    // For .button { :hover { } } -> .button:hover
    // For .outer { .inner { } } -> .outer .inner (with Children combinator)
    fn combine_paths(
        parent_paths: &[Vec<CssPathSelector>],
        child_path: &[CssPathSelector],
        is_pseudo_only: bool,
    ) -> Vec<Vec<CssPathSelector>> {
        if parent_paths.is_empty() {
            vec![child_path.to_vec()]
        } else {
            parent_paths
                .iter()
                .map(|parent| {
                    let mut combined = parent.clone();
                    if !is_pseudo_only && !child_path.is_empty() {
                        // Add implicit descendant combinator for non-pseudo selectors
                        combined.push(CssPathSelector::Children);
                    }
                    combined.extend(child_path.iter().cloned());
                    combined
                })
                .collect()
        }
    }

    // State for `@keyframes` stop-collection mode until its closing brace pops into `keyframes_out`.
    struct KfCapture {
        name: String,
        stops: Vec<crate::css::KeyframeStop>,
        selectors: Vec<String>,
        props: Vec<CssProperty>,
        in_stop: bool,
    }

    let mut css_blocks = Vec::new();
    let mut warnings = Vec::new();

    let mut block_nesting = 0_usize;
    let mut last_path: Vec<CssPathSelector> = Vec::new();
    let mut last_error_location = ErrorLocation { original_pos: 0 };

    // Stack for tracking @-rule conditions (e.g., @media, @lang, @os)
    // Each entry contains the conditions and the nesting level where they were introduced
    let mut at_rule_stack: Vec<(Vec<DynamicSelector>, usize)> = Vec::new();
    // How many conditions are in it.
    let mut conditions_open = 0_usize;
    // Pending @-rule that needs to be combined with AtStr tokens
    let mut pending_at_rule: Option<&str> = None;
    // Collect multiple AtStr tokens (e.g., "screen", "(min-width: 800px)" for compound media
    // queries)
    let mut pending_at_str_parts: Vec<String> = Vec::new();
    let mut keyframes_capture: Option<KfCapture> = None;

    // State for `@page` blocks: collects nested `@footnote` declarations under
    // [`footnote_area_path`]; skips `@page` descriptors, margin boxes, and named pages.
    #[allow(clippy::items_after_statements)]
    struct PageCapture<'a> {
        /// True when the rule has an unsupported page selector and is skipped.
        ignored: bool,
        /// How many blocks are open inside the `@page` block.
        depth: usize,
        /// The name of the at-rule whose block comes next.
        pending: Option<&'a str>,
        /// Inside the `@footnote` block (at depth 1).
        in_footnote: bool,
        declarations: BTreeMap<&'a str, (&'a str, ErrorLocationRange)>,
    }
    let mut page_capture: Option<PageCapture<'a>> = None;

    // Stack of active nested selector scopes.
    let mut nesting_stack: Vec<NestingLevel<'a>> = Vec::new();
    // Current accumulated paths before BlockStart
    let mut current_paths: Vec<Vec<CssPathSelector>> = Vec::new();
    // Current declarations at current level
    let mut current_declarations: BTreeMap<&str, (&str, ErrorLocationRange)> = BTreeMap::new();
    // Invalidates the whole rule when any selector fails to parse (Selectors 4 section 3.7),
    // preventing partial selectors from widening matches.
    let mut selector_invalid = false;

    // Safety: limit maximum iterations to prevent infinite loops
    // A reasonable limit is 10x the input length (each char could produce at most a few tokens)
    let max_iterations = css_string.len().saturating_mul(10).max(1000);
    let mut iterations = 0_usize;
    let mut last_position = 0_usize;
    let mut stuck_count = 0_usize;

    loop {
        // Safety check 1: Maximum iterations
        iterations += 1;
        if iterations > max_iterations {
            warnings.push(CssParseWarnMsg {
                warning: CssParseWarnMsgInner::MalformedStructure {
                    message: "Parser iteration limit exceeded - possible infinite loop",
                },
                location: ErrorLocationRange {
                    start: last_error_location,
                    end: get_error_location(tokenizer),
                },
            });
            break;
        }

        // Safety check 2: Detect if parser is stuck (position not advancing)
        let current_position = tokenizer.pos();
        if current_position == last_position {
            stuck_count += 1;
            if stuck_count > 10 {
                warnings.push(CssParseWarnMsg {
                    warning: CssParseWarnMsgInner::MalformedStructure {
                        message: "Parser stuck - position not advancing",
                    },
                    location: ErrorLocationRange {
                        start: last_error_location,
                        end: get_error_location(tokenizer),
                    },
                });
                break;
            }
        } else {
            stuck_count = 0;
            last_position = current_position;
        }

        let token = match tokenizer.parse_next() {
            Ok(token) => token,
            Err(e) => {
                let error_location = get_error_location(tokenizer);
                // Emit the dedicated "Unclosed blocks" warning when `UnexpectedEndOfStream`
                // occurs while scanning inside an open block.
                let warning = if block_nesting != 0 {
                    CssParseWarnMsgInner::MalformedStructure {
                        message: "Unclosed blocks at end of file",
                    }
                } else {
                    CssParseWarnMsgInner::ParseError(e.into())
                };
                warnings.push(CssParseWarnMsg {
                    warning,
                    location: ErrorLocationRange {
                        start: last_error_location,
                        end: error_location,
                    },
                });
                // On error, break to avoid infinite loop - the tokenizer may be stuck
                break;
            }
        };

        macro_rules! warn_and_continue {
            ($warning:expr) => {{
                warnings.push(CssParseWarnMsg {
                    warning: $warning,
                    location: ErrorLocationRange {
                        start: last_error_location,
                        end: get_error_location(tokenizer),
                    },
                });
                continue;
            }};
        }

        if let Some(cap) = page_capture.as_mut() {
            let mut close_page = false;
            let mut eos = false;
            match token {
                Token::AtRule(name) => cap.pending = Some(name),
                Token::BlockStart => {
                    block_nesting += 1;
                    cap.depth += 1;
                    let nested = cap.pending.take();
                    let footnote = nested.is_some_and(|n| n.eq_ignore_ascii_case("footnote"));
                    if cap.depth == 1 && footnote && !cap.ignored {
                        cap.in_footnote = true;
                        cap.declarations.clear();
                    } else if cap.depth == 1
                        && !cap.ignored
                        && nested.is_some_and(is_margin_box_rule)
                    {
                        // A margin box is skipped, and its author is told (a
                        // rule skipped whole has said so for all it holds).
                        warnings.push(CssParseWarnMsg {
                            warning: CssParseWarnMsgInner::MalformedStructure {
                                message: "@page margin boxes (@top-center, @bottom-center, ...) \
                                          are not supported, the rule is skipped: a header, a \
                                          footer and page numbers are set in the page setup of \
                                          the layout",
                            },
                            location: ErrorLocationRange {
                                start: last_error_location,
                                end: get_error_location(tokenizer),
                            },
                        });
                    }
                }
                Token::Declaration(key, val) => {
                    if cap.in_footnote && cap.depth == 1 {
                        let location = ErrorLocationRange {
                            start: last_error_location,
                            end: get_error_location(tokenizer),
                        };
                        cap.declarations.insert(key, (val, location));
                    }
                }
                Token::BlockEnd => {
                    block_nesting = block_nesting.saturating_sub(1);
                    if cap.depth == 0 {
                        close_page = true;
                    } else {
                        if cap.in_footnote && cap.depth == 1 {
                            cap.in_footnote = false;
                            if !cap.declarations.is_empty() {
                                css_blocks.push(UnparsedCssRuleBlock {
                                    path: footnote_area_path(),
                                    declarations: core::mem::take(&mut cap.declarations),
                                    conditions: Vec::new(),
                                });
                            }
                        }
                        cap.depth -= 1;
                    }
                }
                Token::EndOfStream => eos = true,
                // Everything else an `@page` rule can hold is skipped.
                _ => {}
            }
            if close_page {
                page_capture = None;
            }
            if eos {
                warnings.push(CssParseWarnMsg {
                    warning: CssParseWarnMsgInner::MalformedStructure {
                        message: "Unclosed blocks at end of file",
                    },
                    location: ErrorLocationRange {
                        start: last_error_location,
                        end: get_error_location(tokenizer),
                    },
                });
                break;
            }
            last_error_location = get_error_location(tokenizer);
            continue;
        }

        if keyframes_capture.is_some() {
            let mut close_kf = false;
            let mut eos = false;
            {
                let cap = keyframes_capture.as_mut().expect("checked is_some above");
                match token {
                    Token::TypeSelector(sel) => {
                        if !cap.in_stop {
                            cap.selectors.push(sel.to_string());
                        }
                    }
                    Token::BlockStart => {
                        block_nesting += 1;
                        cap.in_stop = true;
                        cap.props.clear();
                    }
                    Token::Declaration(key, val) => {
                        if cap.in_stop {
                            let key_map = crate::props::property::css_key_map();
                            if let Some(ty) = CssPropertyType::from_str(key.trim(), key_map) {
                                if let Ok(prop) = parse_css_property(ty, val.trim()) {
                                    cap.props.push(prop);
                                }
                            }
                        }
                    }
                    Token::BlockEnd => {
                        block_nesting = block_nesting.saturating_sub(1);
                        if cap.in_stop {
                            cap.in_stop = false;
                            // One stop per comma-listed selector; they share
                            // the declaration set. Unknown selectors skip.
                            let props = core::mem::take(&mut cap.props);
                            for sel in cap.selectors.drain(..) {
                                if let Some(permille) = stop_selector_permille(&sel) {
                                    if room.take(1, props.len()) == Room::Spent {
                                        break;
                                    }
                                    cap.stops.push(crate::css::KeyframeStop {
                                        permille,
                                        props: props.clone().into(),
                                    });
                                }
                            }
                        } else {
                            close_kf = true;
                        }
                    }
                    Token::EndOfStream => {
                        eos = true;
                    }
                    // Comma between stop selectors needs no action (they
                    // accumulate); anything else unsupported is skipped.
                    _ => {}
                }
            }
            if close_kf {
                let mut cap = keyframes_capture.take().expect("close_kf implies capture");
                cap.stops.sort_by_key(|st| st.permille);
                keyframes_out.push(crate::css::Keyframes {
                    name: cap.name.into(),
                    stops: cap.stops.into(),
                });
            }
            if eos {
                warnings.push(CssParseWarnMsg {
                    warning: CssParseWarnMsgInner::MalformedStructure {
                        message: "Unclosed blocks at end of file",
                    },
                    location: ErrorLocationRange {
                        start: last_error_location,
                        end: get_error_location(tokenizer),
                    },
                });
                break;
            }
            last_error_location = get_error_location(tokenizer);
            continue;
        }

        match token {
            Token::AtRule(rule_name) => {
                // Store the @-rule name to combine with the following AtStr tokens
                pending_at_rule = Some(rule_name);
                pending_at_str_parts.clear();
            }
            Token::AtStr(content) => {
                // Collect AtStr tokens until we see BlockStart
                if pending_at_rule.is_some() {
                    // Skip "and" keyword, it's just a separator
                    if !content.eq_ignore_ascii_case("and") {
                        pending_at_str_parts.push(content.to_string());
                    }
                }
            }
            Token::BlockStart => {
                // `@keyframes <name> {` enters stop-collection mode without selector or
                // enclosing-condition gating.
                if pending_at_rule.is_some_and(|r| r.eq_ignore_ascii_case("page")) {
                    pending_at_rule = None;
                    // A page selector (`@page :first`, `@page chapter`):
                    // not supported, the rule is skipped whole.
                    let ignored = !pending_at_str_parts.is_empty()
                        || !last_path.is_empty()
                        || !current_paths.is_empty()
                        || selector_invalid;
                    pending_at_str_parts.clear();
                    last_path.clear();
                    current_paths.clear();
                    selector_invalid = false;
                    block_nesting += 1;
                    page_capture = Some(PageCapture {
                        ignored,
                        depth: 0,
                        pending: None,
                        in_footnote: false,
                        declarations: BTreeMap::new(),
                    });
                    if ignored {
                        warnings.push(CssParseWarnMsg {
                            warning: CssParseWarnMsgInner::MalformedStructure {
                                message: "@page with a page selector is not supported, the rule \
                                          is skipped",
                            },
                            location: ErrorLocationRange {
                                start: last_error_location,
                                end: get_error_location(tokenizer),
                            },
                        });
                    }
                    last_error_location = get_error_location(tokenizer);
                    continue;
                }
                if pending_at_rule.is_some_and(|r| r.eq_ignore_ascii_case("keyframes")) {
                    pending_at_rule = None;
                    let name = pending_at_str_parts.join(" ");
                    pending_at_str_parts.clear();
                    block_nesting += 1;
                    keyframes_capture = Some(KfCapture {
                        name,
                        stops: Vec::new(),
                        selectors: Vec::new(),
                        props: Vec::new(),
                        in_stop: false,
                    });
                    last_error_location = get_error_location(tokenizer);
                    continue;
                }
                // Whether this `{` opens an @-rule block (as opposed to a
                // selector's) - decided before the pending name is consumed.
                let opens_at_rule = pending_at_rule.is_some();
                // Process pending @-rule with all collected AtStr parts
                if let Some(rule_name) = pending_at_rule.take() {
                    let combined_content = pending_at_str_parts.join(" and ");
                    pending_at_str_parts.clear();

                    let conditions = match rule_name.to_lowercase().as_str() {
                        "media" => parse_media_conditions(&combined_content),
                        "lang" => parse_lang_condition(&combined_content)
                            .into_iter()
                            .collect(),
                        "os" => {
                            crate::dynamic_selector::parse_os_at_rule_content(&combined_content)
                                .unwrap_or_default()
                        }
                        "theme" => parse_theme_condition(&combined_content)
                            .into_iter()
                            .collect(),
                        "container" => parse_container_conditions(&combined_content),
                        _ => {
                            // Unknown @-rule, ignore
                            Vec::new()
                        }
                    };

                    if !conditions.is_empty() {
                        // Push conditions to stack, will be applied to nested rules
                        conditions_open += conditions.len();
                        at_rule_stack.push((conditions, block_nesting + 1));
                    }
                }

                block_nesting += 1;

                let parent_invalid = nesting_stack.last().is_some_and(|l| l.invalid);
                if selector_invalid || parent_invalid {
                    last_path.clear();
                    current_paths.clear();
                    selector_invalid = false;
                    nesting_stack.push(NestingLevel {
                        paths: Vec::new(),
                        parts: 0,
                        declarations: std::mem::take(&mut current_declarations),
                        depth: block_nesting,
                        invalid: true,
                    });
                    last_error_location = get_error_location(tokenizer);
                    continue;
                }

                // A rule for which there is no room is dropped as an invalid one is, and said so.
                macro_rules! drop_the_rule {
                    () => {{
                        warnings.push(CssParseWarnMsg {
                            warning: CssParseWarnMsgInner::MalformedStructure {
                                message: TOO_MANY_RULES,
                            },
                            location: ErrorLocationRange {
                                start: last_error_location,
                                end: get_error_location(tokenizer),
                            },
                        });
                        last_path.clear();
                        current_paths.clear();
                        nesting_stack.push(NestingLevel {
                            paths: Vec::new(),
                            parts: 0,
                            declarations: std::mem::take(&mut current_declarations),
                            depth: block_nesting,
                            invalid: true,
                        });
                        last_error_location = get_error_location(tokenizer);
                        continue;
                    }};
                }
                let parent_size = nesting_stack
                    .last()
                    .map_or((0, 0), |parent| (parent.paths.len(), parent.parts));

                // If we have a selector, push current state onto nesting stack
                if !current_paths.is_empty() || !last_path.is_empty() {
                    // Finalize current_paths with last_path
                    if !last_path.is_empty() {
                        current_paths.push(last_path.clone());
                        last_path.clear();
                    }

                    // Get parent paths and combine with current paths. Beyond
                    // MAX_NESTING_DEPTH, stop combining with the ancestor chain to
                    // bound the O(depth^2) path-cloning (see the const's doc above).
                    let own_parts: usize = current_paths.iter().map(Vec::len).sum();
                    let stands_alone = block_nesting > MAX_NESTING_DEPTH || parent_size.0 == 0;
                    let parts = if stands_alone {
                        // As long as its text.
                        own_parts
                    } else {
                        match room.take_pairs(parent_size, (current_paths.len(), own_parts)) {
                            Pairs::Fit(parts) => parts,
                            Pairs::TooMany => drop_the_rule!(),
                        }
                    };
                    let combined_paths: Vec<Vec<CssPathSelector>> = if stands_alone {
                        std::mem::take(&mut current_paths)
                    } else {
                        let parent_paths = get_parent_paths(&nesting_stack);
                        // Combine each parent path with each current path
                        let mut result = Vec::new();
                        for parent in &parent_paths {
                            for child in &current_paths {
                                // A bare nested `::before`/`::after` attaches to the parent
                                // selector (e.g. from `with_css`).
                                if let Some(tag) = bare_generated_pseudo_element(child) {
                                    let mut combined = parent.clone();
                                    push_generated_pseudo_element(&mut combined, tag);
                                    combined.extend(child[3..].iter().cloned());
                                    result.push(combined);
                                    continue;
                                }
                                // Check if child starts with pseudo-selector
                                let is_pseudo_only = child.first().is_some_and(|s| {
                                    matches!(s, CssPathSelector::PseudoSelector(_))
                                });
                                let mut combined = parent.clone();
                                if !is_pseudo_only && !child.is_empty() {
                                    combined.push(CssPathSelector::Children);
                                }
                                combined.extend(child.iter().cloned());
                                result.push(combined);
                            }
                        }
                        result
                    };

                    // Push to nesting stack
                    nesting_stack.push(NestingLevel {
                        paths: combined_paths,
                        parts,
                        declarations: std::mem::take(&mut current_declarations),
                        depth: block_nesting,
                        invalid: false,
                    });
                    current_paths.clear();
                } else if opens_at_rule && !nesting_stack.is_empty() {
                    // A nested @-rule inside a rule block inherits the parent's selectors.
                    // Emit declarations collected before this block now (under parent conditions)
                    // and retain subsequent ones for the parent's `}` to preserve source order.
                    let (paths, parts) = parent_size;
                    let copied = current_declarations.len().saturating_add(conditions_open);
                    if room.take(1, parts) == Room::Spent || room.take(paths, copied) == Room::Spent
                    {
                        drop_the_rule!();
                    }
                    let parent_paths = get_parent_paths(&nesting_stack);
                    let before = std::mem::take(&mut current_declarations);
                    if !parent_paths.is_empty() && !before.is_empty() {
                        let parent_conditions: Vec<DynamicSelector> = at_rule_stack
                            .iter()
                            .filter(|(_, level)| *level < block_nesting)
                            .flat_map(|(conds, _)| conds.iter().cloned())
                            .collect();
                        css_blocks.extend(parent_paths.iter().map(|path| UnparsedCssRuleBlock {
                            path: CssPath {
                                selectors: path.clone().into(),
                            },
                            declarations: before.clone(),
                            conditions: parent_conditions.clone(),
                        }));
                    }
                    nesting_stack.push(NestingLevel {
                        paths: parent_paths,
                        parts,
                        declarations: BTreeMap::default(),
                        depth: block_nesting,
                        invalid: false,
                    });
                }
            }
            Token::Comma => {
                // Comma separates selectors
                if !last_path.is_empty() {
                    current_paths.push(last_path.clone());
                    last_path.clear();
                }
            }
            Token::BlockEnd => {
                if block_nesting == 0 {
                    warn_and_continue!(CssParseWarnMsgInner::MalformedStructure {
                        message: "Block end without matching block start"
                    });
                }

                // Emit CSS blocks for all paths at this level, under the @-rules open around it
                if let Some(level) = nesting_stack.last() {
                    if !level.invalid && !level.paths.is_empty() && !current_declarations.is_empty()
                    {
                        let copied = current_declarations.len().saturating_add(conditions_open);
                        match (
                            room.take(1, level.parts),
                            room.take(level.paths.len(), copied),
                        ) {
                            (Room::Left, Room::Left) => {
                                let conditions: Vec<DynamicSelector> = at_rule_stack
                                    .iter()
                                    .flat_map(|(conds, _)| conds.iter().cloned())
                                    .collect();
                                css_blocks.extend(level.paths.iter().map(|path| {
                                    UnparsedCssRuleBlock {
                                        path: CssPath {
                                            selectors: path.clone().into(),
                                        },
                                        declarations: current_declarations.clone(),
                                        conditions: conditions.clone(),
                                    }
                                }));
                            }
                            (Room::Spent, _) | (Room::Left, Room::Spent) => {
                                warnings.push(CssParseWarnMsg {
                                    warning: CssParseWarnMsgInner::MalformedStructure {
                                        message: TOO_MANY_RULES,
                                    },
                                    location: ErrorLocationRange {
                                        start: last_error_location,
                                        end: get_error_location(tokenizer),
                                    },
                                });
                            }
                        }
                    }
                }

                // Pop @-rule conditions that are at this nesting level
                while let Some((_, level)) = at_rule_stack.last() {
                    if *level >= block_nesting {
                        if let Some((closed, _)) = at_rule_stack.pop() {
                            conditions_open -= closed.len();
                        }
                    } else {
                        break;
                    }
                }

                block_nesting = block_nesting.saturating_sub(1);

                // Pop from nesting stack if we have one
                if let Some(level) = nesting_stack.pop() {
                    // Restore parent declarations
                    current_declarations = level.declarations;
                }

                last_path.clear();
                current_paths.clear();
                selector_invalid = false;
            }
            Token::UniversalSelector => {
                last_path.push(CssPathSelector::Global);
            }
            Token::TypeSelector(div_type) => match NodeTypeTag::from_str(div_type) {
                Ok(nt) => last_path.push(CssPathSelector::Type(nt)),
                Err(e) => {
                    selector_invalid = true;
                    warn_and_continue!(CssParseWarnMsgInner::SkippedRule {
                        selector: Some(div_type),
                        error: e.into(),
                    });
                }
            },
            Token::IdSelector(id) => {
                last_path.push(CssPathSelector::Id(id.to_string().into()));
            }
            Token::ClassSelector(class) => {
                last_path.push(CssPathSelector::Class(class.to_string().into()));
            }
            Token::Combinator(Combinator::GreaterThan) => {
                last_path.push(CssPathSelector::DirectChildren);
            }
            Token::Combinator(Combinator::Space) => {
                last_path.push(CssPathSelector::Children);
            }
            Token::Combinator(Combinator::Plus) => {
                last_path.push(CssPathSelector::AdjacentSibling);
            }
            Token::Combinator(Combinator::Tilde) => {
                last_path.push(CssPathSelector::GeneralSibling);
            }
            Token::PseudoClass { selector, value }
            | Token::DoublePseudoClass { selector, value }
                if value.is_none() && is_selection_pseudo_element(selector) =>
            {
                last_path.push(CssPathSelector::PseudoSelector(CssPathPseudoSelector::Lang(SELECTION_MARK.into())));
            }
            Token::PseudoClass { selector, value }
            | Token::DoublePseudoClass { selector, value }
                if value.is_none() && generated_pseudo_element(selector).is_some() =>
            {
                if let Some(tag) = generated_pseudo_element(selector) {
                    push_generated_pseudo_element(&mut last_path, tag);
                }
            }
            Token::PseudoClass { selector, value }
            | Token::DoublePseudoClass { selector, value } => {
                match pseudo_selector_from_str(selector, value) {
                    Ok(ps) => last_path.push(CssPathSelector::PseudoSelector(ps)),
                    Err(e) => {
                        selector_invalid = true;
                        warn_and_continue!(CssParseWarnMsgInner::SkippedRule {
                            selector: Some(selector),
                            error: e.into(),
                        });
                    }
                }
            }
            Token::AttributeSelector(attr) => {
                if let Some(sel) = parse_attribute_selector(attr) {
                    last_path.push(CssPathSelector::Attribute(sel));
                } else {
                    selector_invalid = true;
                    warn_and_continue!(CssParseWarnMsgInner::MalformedStructure {
                        message: "Malformed attribute selector, rule skipped",
                    })
                }
            }
            Token::Declaration(key, val) => {
                let location = ErrorLocationRange {
                    start: last_error_location,
                    end: get_error_location(tokenizer),
                };
                // Drop invalid repeat declarations before overwriting an earlier valid value for
                // the same key; the kept value is fully parsed in `css_blocks_to_stylesheet`.
                let invalid_repeat = if !key.starts_with("--")
                    && current_declarations.contains_key(key)
                {
                    parse_declaration_resilient(
                        key,
                        val,
                        location,
                        crate::props::property::css_key_map(),
                    )
                    .err()
                } else {
                    None
                };
                match invalid_repeat {
                    Some(error) => warnings.push(CssParseWarnMsg {
                        warning: CssParseWarnMsgInner::SkippedDeclaration {
                            key,
                            value: val,
                            error,
                        },
                        location,
                    }),
                    None => {
                        current_declarations.insert(key, (val, location));
                    }
                }
            }
            Token::EndOfStream => {
                if block_nesting != 0 {
                    warnings.push(CssParseWarnMsg {
                        warning: CssParseWarnMsgInner::MalformedStructure {
                            message: "Unclosed blocks at end of file",
                        },
                        location: ErrorLocationRange {
                            start: last_error_location,
                            end: get_error_location(tokenizer),
                        },
                    });
                }
                break;
            }
            _ => { /* Ignore unsupported tokens */ }
        }

        last_error_location = get_error_location(tokenizer);
    }

    // Process the collected CSS blocks and convert warnings
    let (stylesheet, mut block_warnings) = css_blocks_to_stylesheet(css_blocks, css_string);
    warnings.append(&mut block_warnings);

    (stylesheet, warnings)
}

fn css_blocks_to_stylesheet<'a>(
    css_blocks: Vec<UnparsedCssRuleBlock<'a>>,
    css_string: &'a str,
) -> (Vec<CssRuleBlock>, Vec<CssParseWarnMsg<'a>>) {
    let css_key_map = crate::props::property::css_key_map();
    let mut warnings = Vec::new();
    let mut parsed_css_blocks = Vec::new();
    let mut said_length_over_limit = false;

    for mut unparsed_css_block in css_blocks {
        let mut declarations = Vec::<CssDeclaration>::new();
        let is_of_selection = take_selection_mark(&mut unparsed_css_block.path);

        for (unparsed_css_key, unparsed_css_value, location) in unparsed_css_block.in_source_order()
        {
            let unparsed_css_key = match property_of_selection(unparsed_css_key) {
                Some(key) if is_of_selection => key,
                None if is_of_selection => {
                    warnings.push(CssParseWarnMsg {
                        warning: CssParseWarnMsgInner::UnsupportedKeyValuePair {
                            key: unparsed_css_key,
                            value: unparsed_css_value,
                        },
                        location,
                    });
                    continue;
                }
                Some(_) | None => unparsed_css_key,
            };
            // Emit `--*` custom property definitions as `CssDeclaration::CustomProperty` so the
            // cascade resolves `var()` against the nearest live definition.
            if let Some(name) = unparsed_css_key.strip_prefix("--") {
                if crate::custom_properties::is_custom_property_name(name) {
                    declarations.push(CssDeclaration::CustomProperty(CssCustomProperty {
                        name: name.into(),
                        value: unparsed_css_value.trim().into(),
                    }));
                } else {
                    warnings.push(CssParseWarnMsg {
                        warning: CssParseWarnMsgInner::UnsupportedKeyValuePair {
                            key: unparsed_css_key,
                            value: unparsed_css_value,
                        },
                        location,
                    });
                }
                continue;
            }
            match parse_declaration_resilient(
                unparsed_css_key,
                unparsed_css_value,
                location,
                css_key_map,
            ) {
                Ok(decls) => {
                    if matches!(parse_var_chain(unparsed_css_value), Some(Ok((_, None)))) {
                        warnings.push(CssParseWarnMsg {
                            warning: CssParseWarnMsgInner::VarWithoutFallback {
                                key: unparsed_css_key,
                                value: unparsed_css_value,
                            },
                            location,
                        });
                    }
                    if let Some(warning) =
                        too_many_shadows(unparsed_css_key, unparsed_css_value, css_key_map)
                    {
                        warnings.push(CssParseWarnMsg { warning, location });
                    }
                    if let Some(warning) =
                        too_many_variation_axes(unparsed_css_key, unparsed_css_value, css_key_map)
                    {
                        warnings.push(CssParseWarnMsg { warning, location });
                    }
                    if let Some(warning) =
                        too_many_font_features(unparsed_css_key, unparsed_css_value, css_key_map)
                    {
                        warnings.push(CssParseWarnMsg { warning, location });
                    }
                    // Said once for a style sheet: a hostile one would write thousands.
                    if !said_length_over_limit
                        && crate::props::basic::pixel::writes_length_over_limit(unparsed_css_value)
                    {
                        said_length_over_limit = true;
                        warnings.push(CssParseWarnMsg {
                            warning: CssParseWarnMsgInner::LengthOverLimit {
                                key: unparsed_css_key,
                                value: unparsed_css_value,
                            },
                            location,
                        });
                    }
                    declarations.extend(decls);
                }
                Err(e) => {
                    warnings.push(CssParseWarnMsg {
                        warning: CssParseWarnMsgInner::SkippedDeclaration {
                            key: unparsed_css_key,
                            value: unparsed_css_value,
                            error: e,
                        },
                        location,
                    });
                }
            }
        }

        parsed_css_blocks.push(CssRuleBlock {
            path: unparsed_css_block.path,
            declarations: declarations.into(),
            conditions: unparsed_css_block.conditions.into(),
            priority: crate::css::rule_priority::AUTHOR,
        });
    }

    (parsed_css_blocks, warnings)
}

/// `value` as a message shows it: its first characters, so a hostile one does not become a message of its own length.
fn shown_value(value: &str) -> &str {
    const SHOWN: usize = 64;
    value.char_indices().nth(SHOWN).map_or(value, |(end, _)| &value[..end])
}

/// Emits a warning when a retained `box-shadow` list exceeds `MAX_BOX_SHADOWS` (excess shadows are dropped).
fn too_many_shadows<'a>(
    key: &'a str,
    value: &'a str,
    css_key_map: &CssKeyMap,
) -> Option<CssParseWarnMsgInner<'a>> {
    use crate::props::style::box_shadow::MAX_BOX_SHADOWS;
    if CombinedCssPropertyType::from_str(key, css_key_map)
        != Some(CombinedCssPropertyType::BoxShadow)
    {
        return None;
    }
    let count = crate::props::basic::parse::split_string_respect_comma(value).len();
    (count > MAX_BOX_SHADOWS).then_some(CssParseWarnMsgInner::TooManyShadows { key, value, count })
}

/// Emits a warning when a retained `font-variation-settings` value exceeds `MAX_VARIATION_AXES`
/// distinct axis tags (excess tags are dropped).
fn too_many_variation_axes<'a>(
    key: &'a str,
    value: &str,
    css_key_map: &CssKeyMap,
) -> Option<CssParseWarnMsgInner<'a>> {
    use crate::props::basic::font_variation::{count_variation_axes, MAX_VARIATION_AXES};
    if CssPropertyType::from_str(key, css_key_map) != Some(CssPropertyType::FontVariationSettings) {
        return None;
    }
    let count = count_variation_axes(strip_important(value))?;
    (count > MAX_VARIATION_AXES).then_some(CssParseWarnMsgInner::TooManyVariationAxes { key, count })
}

/// Emits a warning when a retained `font-feature-settings` value exceeds `MAX_FONT_FEATURES`
/// distinct feature tags (excess tags are dropped).
fn too_many_font_features<'a>(
    key: &'a str,
    value: &str,
    css_key_map: &CssKeyMap,
) -> Option<CssParseWarnMsgInner<'a>> {
    use crate::props::basic::font::{count_font_features, MAX_FONT_FEATURES};
    if CssPropertyType::from_str(key, css_key_map) != Some(CssPropertyType::FontFeatureSettings) {
        return None;
    }
    let count = count_font_features(strip_important(value))?;
    (count > MAX_FONT_FEATURES).then_some(CssParseWarnMsgInner::TooManyFontFeatures { key, count })
}

/// Strips a trailing `!important` flag (CSS Cascade 4 section 6.4, ASCII case-insensitive).
///
/// Value parsers do not accept `!important`, and `!important` precedence over inline styles is
/// not modeled yet.
fn strip_important(value: &str) -> &str {
    let trimmed = value.trim_end();
    let Some(cut) = trimmed.len().checked_sub("important".len()) else {
        return value;
    };
    match (trimmed.get(cut..), trimmed.get(..cut)) {
        (Some(flag), Some(before)) if flag.eq_ignore_ascii_case("important") => before
            .trim_end()
            .strip_suffix('!')
            .map_or(value, str::trim_end),
        _ => value,
    }
}

fn parse_declaration_resilient<'a>(
    unparsed_css_key: &'a str,
    unparsed_css_value: &'a str,
    location: ErrorLocationRange,
    css_key_map: &CssKeyMap,
) -> Result<Vec<CssDeclaration>, CssParseErrorInner<'a>> {
    let unparsed_css_value = strip_important(unparsed_css_value);
    let mut declarations = Vec::new();

    if let Some(combined_key) = CombinedCssPropertyType::from_str(unparsed_css_key, css_key_map) {
        // `padding: env(safe-area-inset-top, 4px)` - unlike `var()`, an `env()` on a shorthand
        // expands the fallback to all longhands so each reads the same variable.
        if let Some(env) = check_if_value_is_css_env(unparsed_css_value) {
            let (env_var, fallback) = env?;
            match parse_combined_css_property(combined_key, fallback) {
                Ok(parsed_props) => {
                    declarations.extend(
                        parsed_props
                            .into_iter()
                            .map(|p| env_declaration(env_var, p)),
                    );
                }
                Err(e) => return Err(CssParseErrorInner::DynamicCssParseError(e.into())),
            }
            return Ok(declarations);
        }
        // `padding: env(safe-area-inset-top, 4px) 8px`: `env()` among shorthand components feeds
        // only the longhands for its position.
        if let Some(expanded) = expand_env_components(combined_key, unparsed_css_value) {
            return expanded;
        }
        // `var()` on a shorthand is ambiguous unless the shorthand expands to a single longhand
        // (such as `background-color`).
        if let Some(chain) = parse_var_chain(unparsed_css_value) {
            let (names, fallback) = chain?;
            let refused = CssParseErrorInner::VarOnShorthandProperty {
                key: combined_key,
                value: unparsed_css_value,
            };
            // `background: var(--bg)`: one layer or one color, so both longhands read the variable.
            if combined_key == CombinedCssPropertyType::Background {
                let defaults = parse_combined_css_property(combined_key, fallback.unwrap_or("initial"));
                let defaults = match defaults {
                    Ok(props) => props,
                    Err(e) => return Err(CssParseErrorInner::DynamicCssParseError(e.into())),
                };
                let longhands = [CssPropertyType::BackgroundContent, CssPropertyType::BackgroundColor];
                if defaults.len() != longhands.len()
                    || !defaults.iter().zip(longhands).all(|(p, t)| p.get_type() == t)
                {
                    return Err(refused);
                }
                declarations.extend(defaults.into_iter().map(|d| var_declaration(&names, d)));
                return Ok(declarations);
            }
            let Ok(mut initial) = parse_combined_css_property(combined_key, "initial") else {
                return Err(refused);
            };
            if initial.len() != 1 {
                return Err(refused);
            }
            let default_value = match fallback {
                None => initial.remove(0),
                Some(f) => match parse_combined_css_property(combined_key, f) {
                    Ok(mut props) if props.len() == 1 => props.remove(0),
                    Ok(_) => return Err(refused),
                    Err(e) => return Err(CssParseErrorInner::DynamicCssParseError(e.into())),
                },
            };
            declarations.push(var_declaration(&names, default_value));
            return Ok(declarations);
        }

        // Attempt to parse combined properties, continue with what succeeds
        match parse_combined_css_property(combined_key, unparsed_css_value) {
            Ok(parsed_props) => {
                declarations.extend(parsed_props.into_iter().map(CssDeclaration::Static));
            }
            Err(e) => return Err(CssParseErrorInner::DynamicCssParseError(e.into())),
        }
    } else if let Some(normal_key) = CssPropertyType::from_str(unparsed_css_key, css_key_map) {
        if let Some(env) = check_if_value_is_css_env(unparsed_css_value) {
            let (env_var, fallback) = env?;
            match parse_css_property(normal_key, fallback) {
                Ok(parsed_fallback) => declarations.push(env_declaration(env_var, parsed_fallback)),
                Err(e) => return Err(CssParseErrorInner::DynamicCssParseError(e.into())),
            }
        } else if let Some(declaration) = env_in_calc_declaration(normal_key, unparsed_css_value) {
            declarations.push(declaration?);
        } else if let Some(chain) = parse_var_chain(unparsed_css_value) {
            // Left unresolved: the cascade resolves it per node, under the
            // live context. No fallback = the property's initial value (the
            // caller warns).
            let (names, fallback) = chain?;
            let default_value = match fallback {
                None => CssProperty::initial(normal_key),
                Some(f) => match parse_css_property(normal_key, f) {
                    Ok(parsed) => parsed,
                    Err(e) => return Err(CssParseErrorInner::DynamicCssParseError(e.into())),
                },
            };
            declarations.push(var_declaration(&names, default_value));
        } else {
            match parse_css_property(normal_key, unparsed_css_value) {
                Ok(parsed_value) => {
                    declarations.push(CssDeclaration::Static(parsed_value));
                }
                Err(e) => return Err(CssParseErrorInner::DynamicCssParseError(e.into())),
            }
        }
    } else {
        return Err(CssParseErrorInner::UnknownPropertyKey(
            unparsed_css_key,
            unparsed_css_value,
        ));
    }

    Ok(declarations)
}

/// The declaration a `var()` becomes: a `Dynamic` naming the variables of
/// its fallback chain in order (`"a,b"`), with the innermost literal as the
/// fallback. Resolved per node by the cascade.
fn var_declaration(names: &[&str], default_value: CssProperty) -> CssDeclaration {
    CssDeclaration::Dynamic(DynamicCssProperty {
        dynamic_id: names.join(",").into(),
        default_value,
    })
}

/// A `var()` chain: the variable names in order and the innermost literal
/// fallback.
type VarChain<'a> = (Vec<&'a str>, Option<&'a str>);

/// Peels nested `var(--a, var(--b, 1px))` fallback chains into `(names, innermost_fallback)`,
/// returning `None` if `value` is not a `var()` call or `Some(Err(..))` if malformed.
fn parse_var_chain(
    unparsed_css_value: &str,
) -> Option<Result<VarChain<'_>, CssParseErrorInner<'_>>> {
    let (first, mut fallback) = match check_if_value_is_css_var(unparsed_css_value)? {
        Ok(found) => found,
        Err(e) => return Some(Err(e)),
    };
    let mut names = vec![first];
    while let Some(f) = fallback {
        match check_if_value_is_css_var(f) {
            Some(Ok((name, next))) => {
                names.push(name);
                fallback = next;
            }
            Some(Err(e)) => return Some(Err(e)),
            None => break,
        }
    }
    Some(Ok((names, fallback.map(str::trim))))
}

/// Parses a single CSS key-value declaration, appending results to `declarations`.
///
/// Unknown property keys are downgraded to warnings (pushed into `warnings`)
/// rather than causing a hard error, so callers can continue processing the
/// remaining declarations in a rule block.
/// # Errors
///
/// Returns an error if `input` is not a valid CSS `css-declaration` value.
pub fn parse_css_declaration<'a>(
    unparsed_css_key: &'a str,
    unparsed_css_value: &'a str,
    location: ErrorLocationRange,
    css_key_map: &CssKeyMap,
    warnings: &mut Vec<CssParseWarnMsg<'a>>,
    declarations: &mut Vec<CssDeclaration>,
) -> Result<(), CssParseErrorInner<'a>> {
    match parse_declaration_resilient(unparsed_css_key, unparsed_css_value, location, css_key_map) {
        Ok(mut decls) => {
            declarations.append(&mut decls);
            Ok(())
        }
        Err(e) => {
            if let CssParseErrorInner::UnknownPropertyKey(key, val) = &e {
                warnings.push(CssParseWarnMsg {
                    warning: CssParseWarnMsgInner::UnsupportedKeyValuePair { key, value: val },
                    location,
                });
                Ok(()) // Continue processing despite unknown property
            } else {
                Err(e) // Propagate other errors
            }
        }
    }
}

/// Builds a cascade-resolved `Dynamic` declaration for known `env()` variables, or a static
/// fallback declaration when unknown.
fn env_declaration(env_var: Option<EnvVariable>, fallback: CssProperty) -> CssDeclaration {
    match env_var {
        Some(v) => CssDeclaration::Dynamic(DynamicCssProperty {
            dynamic_id: v.dynamic_id(),
            default_value: fallback,
        }),
        None => CssDeclaration::Static(fallback),
    }
}

/// Parses a standalone `env(<name> [, <fallback>])` call or `system:` length reference.
///
/// Known names without a fallback default to `"0px"`, while unknown names without a fallback
/// return an error. Compound expressions are handled by [`env_in_calc_declaration`] and
/// [`expand_env_components`].
fn check_if_value_is_css_env(
    unparsed_css_value: &str,
) -> Option<Result<(Option<EnvVariable>, &str), CssParseErrorInner<'_>>> {
    const KNOWN_NAME_DEFAULT: &str = "0px";

    if let Some(system_length) = EnvVariable::from_system_length(unparsed_css_value) {
        return Some(Ok((Some(system_length), KNOWN_NAME_DEFAULT)));
    }
    let trimmed = unparsed_css_value.trim();
    if !is_one_call(trimmed) {
        return None;
    }
    let (_, brace_contents) = parse_parentheses(trimmed, &["env"]).ok()?;

    let mut parts = brace_contents.splitn(2, ',');
    let name = parts.next().unwrap_or("").trim();
    let fallback = parts.next().map(str::trim).filter(|f| !f.is_empty());
    let env_var = EnvVariable::from_css_name(name);

    Some(match (env_var, fallback) {
        (Some(v), Some(f)) => Ok((Some(v), f)),
        (Some(v), None) => Ok((Some(v), KNOWN_NAME_DEFAULT)),
        (None, Some(f)) => Ok((None, f)),
        (None, None) => Err(DynamicCssParseError::InvalidBraceContents(brace_contents).into()),
    })
}

/// Handles a longhand `calc(...)` containing `env(...)` calls (e.g. `calc(100% - env(...))`).
///
/// Validates the expression with fallback values (`"0px"` for known names without one) and emits
/// a `Dynamic` declaration prefixed with [`ENV_DYNAMIC_ID_PREFIX`] for cascade substitution.
fn env_in_calc_declaration(
    key: CssPropertyType,
    value: &str,
) -> Option<Result<CssDeclaration, CssParseErrorInner<'_>>> {
    let trimmed = value.trim();
    let is_calc = trimmed
        .get(.."calc(".len())
        .is_some_and(|head| head.eq_ignore_ascii_case("calc("));
    if !is_calc || !is_one_call(trimmed) || !trimmed.contains("env(") {
        return None;
    }
    let refused = || {
        CssParseErrorInner::DynamicCssParseError(DynamicCssParseError::UnexpectedValue(
            CssParsingError::InvalidValue(crate::props::basic::error::InvalidValueErr(value)),
        ))
    };
    let with_fallbacks =
        crate::custom_properties::substitute_env(trimmed, |variable, fallback| {
            match (variable, fallback) {
                (_, Some(f)) => Some(f.to_string()),
                (Some(_), None) => Some("0px".to_string()),
                (None, None) => None,
            }
        });
    let Some(with_fallbacks) = with_fallbacks else {
        return Some(Err(refused()));
    };
    let Ok(default_value) = parse_css_property(key, &with_fallbacks) else {
        return Some(Err(refused()));
    };
    Some(Ok(CssDeclaration::Dynamic(DynamicCssProperty {
        dynamic_id: alloc::format!("{ENV_DYNAMIC_ID_PREFIX}{trimmed}").into(),
        default_value,
    })))
}

/// Expands shorthands containing `env(...)` or `system:` length components (e.g. `padding: env(...) 8px`).
///
/// Probes with distinct lengths to identify which longhands each component feeds, turning only
/// whole-value longhands into `Dynamic` declarations and rejecting partial compound uses.
fn expand_env_components(
    key: CombinedCssPropertyType,
    value: &str,
) -> Option<Result<Vec<CssDeclaration>, CssParseErrorInner<'_>>> {
    const PROBES: [&str; 2] = ["1px", "2px"];

    if !value.contains("env(") && !value.contains("system:") {
        return None;
    }
    let components = crate::props::basic::parse::split_string_respect_whitespace(value);
    // (component index, its variable) for every `env()` component; the
    // value with each `env()` replaced by its fallback.
    let mut envs: Vec<(usize, Option<EnvVariable>)> = Vec::new();
    let mut with_fallbacks: Vec<&str> = Vec::with_capacity(components.len());
    for (i, component) in components.iter().copied().enumerate() {
        match check_if_value_is_css_env(component) {
            None => with_fallbacks.push(component),
            Some(Err(e)) => return Some(Err(e)),
            Some(Ok((env_var, fallback))) => {
                envs.push((i, env_var));
                with_fallbacks.push(fallback);
            }
        }
    }
    if envs.is_empty() {
        return None;
    }

    let refused = || {
        CssParseErrorInner::DynamicCssParseError(DynamicCssParseError::UnexpectedValue(
            CssParsingError::InvalidValue(
                crate::props::basic::error::InvalidValueErr(value),
            ),
        ))
    };
    let expand = |parts: &[&str]| parse_combined_css_property(key, &parts.join(" ")).ok();

    let Some(longhands) = expand(&with_fallbacks[..]) else {
        return Some(Err(refused()));
    };
    // The variable each longhand reads (`Some(None)`: an unknown name, the
    // fallback statically); `None`: no `env()` feeds it.
    let mut fed_by: Vec<Option<Option<EnvVariable>>> = alloc::vec![None; longhands.len()];
    for &(i, env_var) in &envs {
        let mut probed = with_fallbacks.clone();
        probed[i] = PROBES[0];
        let low = expand(&probed[..]);
        probed[i] = PROBES[1];
        let high = expand(&probed[..]);
        let (Some(low), Some(high)) = (low, high) else {
            return Some(Err(refused()));
        };
        if low.len() != longhands.len() || high.len() != longhands.len() {
            return Some(Err(refused()));
        }
        let mut feeds_any = false;
        for (slot, (l, h)) in low.iter().zip(high.iter()).enumerate() {
            if l == h {
                continue;
            }
            let whole = parse_css_property(l.get_type(), PROBES[0]).ok();
            if whole.as_ref() != Some(l) {
                return Some(Err(refused()));
            }
            fed_by[slot] = Some(env_var);
            feeds_any = true;
        }
        if !feeds_any {
            return Some(Err(refused()));
        }
    }

    Some(Ok(longhands
        .into_iter()
        .zip(fed_by)
        .map(|(property, env)| match env {
            Some(env_var) => env_declaration(env_var, property),
            None => CssDeclaration::Static(property),
        })
        .collect()))
}

/// Returns true if `value` (trimmed) is a single function call whose matching `)` is the final
/// byte, skipping nested parentheses and quoted strings.
fn is_one_call(value: &str) -> bool {
    let Some(open) = value.find('(') else {
        return false;
    };
    let args = &value[open + 1..];
    crate::custom_properties::closing_paren(args).is_some_and(|close| close + 1 == args.len())
}

/// Parses a standalone `var(--<name> [, <fallback>])` call (via [`is_one_call`] so trailing
/// tokens are not truncated), returning `(name, untrimmed_fallback)`.
fn check_if_value_is_css_var(
    unparsed_css_value: &str,
) -> Option<Result<(&str, Option<&str>), CssParseErrorInner<'_>>> {
    let trimmed = unparsed_css_value.trim();
    if !is_one_call(trimmed) {
        return None;
    }
    let (_, brace_contents) = parse_parentheses(trimmed, &["var"]).ok()?;

    // value is a CSS variable, i.e. var(--main-bg-color)
    Some(
        parse_css_variable_brace_contents(brace_contents)
            .ok_or_else(|| DynamicCssParseError::InvalidBraceContents(brace_contents).into()),
    )
}

/// Returns true if `name` (without `@`) names a CSS Paged Media 3 page-margin box.
fn is_margin_box_rule(name: &str) -> bool {
    ["top-", "bottom-", "left-", "right-"].iter().any(|side| {
        name.get(..side.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(side))
    })
}

/// Parses the brace contents of a css var, i.e.:
///
/// ```no_run,ignore
/// "--main-bg-col, blue" => (Some("main-bg-col"), Some("blue"))
/// "--main-bg-col"       => (Some("main-bg-col"), None)
/// ```
fn parse_css_variable_brace_contents(input: &str) -> Option<(&str, Option<&str>)> {
    // Shared splitter with cascade substitution (splits at the first top-level comma).
    crate::custom_properties::split_var_arguments(input)
}

#[cfg(test)]
#[allow(
    clippy::all,
    clippy::pedantic,
    clippy::nursery,
    unused_qualifications,
    single_use_lifetimes
)]
mod autotest_generated {
    use super::*;
    use crate::css::CssNthChildPattern;

    // ---------------------------------------------------------------------
    // helpers
    // ---------------------------------------------------------------------

    /// Catches panics in `f` as `Err(message)` so panicking tests report failure cleanly.
    fn catch<R>(f: impl FnOnce() -> R) -> Result<R, String> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|e| {
            e.downcast_ref::<String>().cloned().unwrap_or_else(|| {
                e.downcast_ref::<&str>().map_or_else(
                    || "<non-string panic payload>".to_string(),
                    |s| (*s).to_string(),
                )
            })
        })
    }

    fn key_map() -> CssKeyMap {
        crate::props::property::get_css_key_map()
    }

    fn loc(start: usize, end: usize) -> ErrorLocationRange {
        ErrorLocationRange {
            start: ErrorLocation {
                original_pos: start,
            },
            end: ErrorLocation { original_pos: end },
        }
    }

    /// A grab-bag of hostile inputs reused across the string parsers.
    const HOSTILE: &[&str] = &[
        "",
        " ",
        "   \t\n\r  ",
        "\0",
        "\u{1F600}",
        "e\u{301}\u{301}\u{301}",
        "-0",
        "0",
        "NaN",
        "inf",
        "-inf",
        "9223372036854775807",
        "-9223372036854775808",
        "18446744073709551616",
        "1e309",
        ";",
        "{}",
        "()",
        "((((",
        "))))",
        "\"",
        "'",
        "\\",
        "//",
        "/*",
        "valid;garbage",
        "  valid  ",
        "a=b=c",
        ":::",
        "--",
    ];

    // parsers -> malformed / huge / boundary / unicode

    // --- pseudo_selector_from_str ----------------------------------------

    #[test]
    fn pseudo_selector_from_str_valid_minimal() {
        assert_eq!(
            pseudo_selector_from_str("hover", None),
            Ok(CssPathPseudoSelector::Hover)
        );
        assert_eq!(
            pseudo_selector_from_str("first", None),
            Ok(CssPathPseudoSelector::First)
        );
        assert_eq!(
            pseudo_selector_from_str("last", None),
            Ok(CssPathPseudoSelector::Last)
        );
        assert_eq!(
            pseudo_selector_from_str("active", None),
            Ok(CssPathPseudoSelector::Active)
        );
        assert_eq!(
            pseudo_selector_from_str("focus", None),
            Ok(CssPathPseudoSelector::Focus)
        );
        assert_eq!(
            pseudo_selector_from_str("seat-focus", None),
            Ok(CssPathPseudoSelector::SeatFocus)
        );
        assert_eq!(
            pseudo_selector_from_str("dragging", None),
            Ok(CssPathPseudoSelector::Dragging)
        );
        assert_eq!(
            pseudo_selector_from_str("drag-over", None),
            Ok(CssPathPseudoSelector::DragOver)
        );
        assert_eq!(
            pseudo_selector_from_str("root", None),
            Ok(CssPathPseudoSelector::Root)
        );
    }

    /// GTK's `:backdrop` (the window is not the active one) has a selector
    /// variant, a printer and a cascade state, but the parser did not know
    /// the name: every `.x:backdrop { .. }` rule was dropped as unknown.
    #[test]
    fn backdrop_is_a_pseudo_class_the_stylesheet_parser_knows() {
        assert_eq!(
            pseudo_selector_from_str("backdrop", None),
            Ok(CssPathPseudoSelector::Backdrop)
        );
    }

    #[test]
    fn pseudo_selector_from_str_nth_child_needs_a_value() {
        assert_eq!(
            pseudo_selector_from_str("nth-child", None),
            Err(CssPseudoSelectorParseError::EmptyNthChild)
        );
        assert_eq!(
            pseudo_selector_from_str("nth-child", Some("2")),
            Ok(CssPathPseudoSelector::NthChild(
                CssNthChildSelector::Number(2)
            ))
        );
    }

    #[test]
    fn pseudo_selector_from_str_lang_strips_quotes() {
        // Both quote styles are stripped, and the inner value is trimmed.
        for v in ["de-DE", "\"de-DE\"", "'de-DE'", "  \"de-DE\"  "] {
            assert_eq!(
                pseudo_selector_from_str("lang", Some(v)),
                Ok(CssPathPseudoSelector::Lang(AzString::from(
                    "de-DE".to_string()
                ))),
                "lang value {v:?} did not normalise to de-DE"
            );
        }
        // A `:lang` with no value is rejected rather than defaulting to "".
        assert!(pseudo_selector_from_str("lang", None).is_err());
    }

    #[test]
    fn pseudo_selector_from_str_empty_and_whitespace_are_rejected() {
        assert!(pseudo_selector_from_str("", None).is_err());
        assert!(pseudo_selector_from_str("   ", None).is_err());
        assert!(pseudo_selector_from_str("\t\n", None).is_err());
        // The selector name is matched verbatim, so a padded name is *not* accepted.
        assert!(pseudo_selector_from_str(" hover ", None).is_err());
    }

    #[test]
    fn pseudo_selector_from_str_garbage_and_unicode_never_panic() {
        for s in HOSTILE {
            for v in [None, Some(*s), Some("2"), Some("\u{1F600}")] {
                let r = catch(|| pseudo_selector_from_str(s, v));
                assert!(
                    r.is_ok(),
                    "pseudo_selector_from_str({s:?}, {v:?}) panicked: {}",
                    r.unwrap_err()
                );
                // No entry in `HOSTILE` is a valid pseudo-selector name.
                assert!(
                    pseudo_selector_from_str(s, v).is_err(),
                    "pseudo_selector_from_str({s:?}, {v:?}) unexpectedly succeeded"
                );
            }
        }
    }

    #[test]
    fn pseudo_selector_from_str_extremely_long_input_terminates() {
        let long = "z".repeat(200_000);
        assert!(pseudo_selector_from_str(&long, None).is_err());
        // A huge *value* on a selector that ignores values must also terminate.
        assert_eq!(
            pseudo_selector_from_str("hover", Some(&long)),
            Ok(CssPathPseudoSelector::Hover)
        );
        // A huge nth-child value is rejected, not parsed into a bogus number.
        assert!(pseudo_selector_from_str("nth-child", Some(&long)).is_err());
    }

    #[test]
    fn pseudo_selector_from_str_deeply_nested_value_does_not_stack_overflow() {
        let nested = "(".repeat(10_000);
        let r = catch(|| pseudo_selector_from_str("nth-child", Some(&nested)).is_err());
        assert_eq!(
            r,
            Ok(true),
            "deeply nested nth-child value was not rejected safely"
        );
    }

    // --- parse_attribute_selector ----------------------------------------

    #[test]
    fn parse_attribute_selector_valid_minimal() {
        let sel = parse_attribute_selector("href").expect("bare attribute name must parse");
        assert_eq!(sel.name.as_str(), "href");
        assert_eq!(sel.op, AttributeMatchOp::Exists);
        assert_eq!(sel.value.clone().into_option(), None);
    }

    #[test]
    fn parse_attribute_selector_all_operators() {
        let cases: [(&str, AttributeMatchOp); 6] = [
            ("a=b", AttributeMatchOp::Eq),
            ("a~=b", AttributeMatchOp::Includes),
            ("a|=b", AttributeMatchOp::DashMatch),
            ("a^=b", AttributeMatchOp::Prefix),
            ("a$=b", AttributeMatchOp::Suffix),
            ("a*=b", AttributeMatchOp::Substring),
        ];
        for (input, expected_op) in cases {
            let sel =
                parse_attribute_selector(input).unwrap_or_else(|| panic!("{input:?} should parse"));
            assert_eq!(sel.name.as_str(), "a", "wrong name for {input:?}");
            assert_eq!(sel.op, expected_op, "wrong op for {input:?}");
            assert_eq!(
                sel.value
                    .clone()
                    .into_option()
                    .map(|v| v.as_str().to_string()),
                Some("b".to_string()),
                "wrong value for {input:?}"
            );
        }
    }

    #[test]
    fn parse_attribute_selector_quotes_are_stripped_and_unbalanced_rejected() {
        for input in ["a=\"b\"", "a='b'", "a=b", "  a  =  \"b\"  "] {
            let sel =
                parse_attribute_selector(input).unwrap_or_else(|| panic!("{input:?} should parse"));
            assert_eq!(
                sel.value
                    .clone()
                    .into_option()
                    .map(|v| v.as_str().to_string()),
                Some("b".to_string()),
                "quotes not stripped for {input:?}"
            );
        }
        // Unbalanced quoting is a hard reject, not a silent half-strip.
        for input in ["a=\"b", "a=b\"", "a='b", "a=b'", "a=\"b'", "a=\"", "a='"] {
            assert!(
                parse_attribute_selector(input).is_none(),
                "unbalanced quote {input:?} should be rejected"
            );
        }
    }

    #[test]
    fn parse_attribute_selector_empty_and_malformed_are_rejected() {
        for input in ["", "   ", "\t\n", "=", "=b", "  =b", "\"a\"", "'a'"] {
            assert!(
                parse_attribute_selector(input).is_none(),
                "{input:?} should be rejected (empty/quoted name)"
            );
        }
        // Names may not contain whitespace.
        assert!(parse_attribute_selector("a b").is_none());
        assert!(parse_attribute_selector("a b=c").is_none());
    }

    #[test]
    fn parse_attribute_selector_unicode_name_is_accepted_and_does_not_panic() {
        let sel = parse_attribute_selector("data-\u{1F600}")
            .expect("a non-ASCII attribute name has no whitespace/quotes, so it is accepted");
        assert_eq!(sel.name.as_str(), "data-\u{1F600}");

        // Multi-byte values must not be sliced mid-char.
        let sel = parse_attribute_selector("lang=\"\u{4E2D}\u{6587}\"").expect("unicode value");
        assert_eq!(
            sel.value
                .clone()
                .into_option()
                .map(|v| v.as_str().to_string()),
            Some("\u{4E2D}\u{6587}".to_string())
        );
    }

    /// Invariant: whatever comes back, the name is never empty and never contains
    /// whitespace or quotes -- those are exactly the cases the parser promises to
    /// reject. This holds regardless of how the operator split is implemented.
    #[test]
    fn parse_attribute_selector_result_invariants_hold_for_hostile_input() {
        let long = format!("a={}", "x".repeat(100_000));
        let nested = format!("a={}", "[".repeat(10_000));
        let mut inputs: Vec<&str> = HOSTILE.to_vec();
        inputs.push(&long);
        inputs.push(&nested);
        inputs.push("title=\"a~=b\"");
        inputs.push("a=b=c");
        inputs.push("[[[[]]]]");

        for input in inputs {
            let parsed = match catch(|| parse_attribute_selector(input)) {
                Ok(p) => p,
                Err(msg) => panic!("parse_attribute_selector({input:?}) panicked: {msg}"),
            };
            if let Some(sel) = parsed {
                let name = sel.name.as_str();
                assert!(!name.is_empty(), "empty name accepted for {input:?}");
                assert!(
                    !name
                        .chars()
                        .any(|c| c.is_whitespace() || c == '"' || c == '\''),
                    "name {name:?} contains whitespace/quotes for input {input:?}"
                );
            }
        }
    }

    // --- strip_attribute_quotes (private) --------------------------------

    #[test]
    fn strip_attribute_quotes_balanced_unquoted_and_unbalanced() {
        // Balanced -> stripped.
        assert_eq!(strip_attribute_quotes("\"abc\""), Some("abc"));
        assert_eq!(strip_attribute_quotes("'abc'"), Some("abc"));
        assert_eq!(strip_attribute_quotes("\"\""), Some(""));
        assert_eq!(strip_attribute_quotes("''"), Some(""));
        // Unquoted -> unchanged.
        assert_eq!(strip_attribute_quotes("abc"), Some("abc"));
        assert_eq!(strip_attribute_quotes(""), Some(""));
        assert_eq!(strip_attribute_quotes("a"), Some("a"));
        // Unbalanced -> None.
        assert_eq!(strip_attribute_quotes("\"abc"), None);
        assert_eq!(strip_attribute_quotes("abc\""), None);
        assert_eq!(strip_attribute_quotes("'abc"), None);
        assert_eq!(strip_attribute_quotes("abc'"), None);
        assert_eq!(strip_attribute_quotes("\"abc'"), None);
        assert_eq!(strip_attribute_quotes("\""), None);
        assert_eq!(strip_attribute_quotes("'"), None);
    }

    /// The function slices with raw byte indices (`&s[1..s.len() - 1]`), so a
    /// multi-byte first/last char is the interesting boundary case. No byte of a
    /// multi-byte UTF-8 sequence can equal `"` (0x22) or `'` (0x27), so the slice
    /// must always land on a char boundary.
    #[test]
    fn strip_attribute_quotes_multibyte_boundaries_never_panic() {
        let cases = [
            "\u{1F600}",
            "\"\u{1F600}\"",
            "'\u{4E2D}\u{6587}'",
            "\u{4E2D}\u{6587}",
            "\"\u{301}\"",
            "\u{301}",
        ];
        for s in cases {
            let r = catch(|| strip_attribute_quotes(s));
            assert!(
                r.is_ok(),
                "strip_attribute_quotes({s:?}) panicked: {}",
                r.unwrap_err()
            );
        }
        assert_eq!(strip_attribute_quotes("\"\u{1F600}\""), Some("\u{1F600}"));
        assert_eq!(strip_attribute_quotes("\u{1F600}"), Some("\u{1F600}"));
    }

    #[test]
    fn strip_attribute_quotes_extremely_long_input_terminates() {
        let long = "x".repeat(500_000);
        assert_eq!(strip_attribute_quotes(&long), Some(long.as_str()));
        let quoted = format!("\"{long}\"");
        assert_eq!(strip_attribute_quotes(&quoted), Some(long.as_str()));
    }

    // --- parse_nth_child_selector / parse_nth_child_pattern (private) -----

    #[test]
    fn parse_nth_child_selector_valid_minimal() {
        assert_eq!(
            parse_nth_child_selector("2"),
            Ok(CssNthChildSelector::Number(2))
        );
        assert_eq!(
            parse_nth_child_selector("0"),
            Ok(CssNthChildSelector::Number(0))
        );
        assert_eq!(
            parse_nth_child_selector("even"),
            Ok(CssNthChildSelector::Even)
        );
        assert_eq!(
            parse_nth_child_selector("odd"),
            Ok(CssNthChildSelector::Odd)
        );
        assert_eq!(
            parse_nth_child_selector("  7  "),
            Ok(CssNthChildSelector::Number(7))
        );
        assert_eq!(
            parse_nth_child_selector("2n+3"),
            Ok(CssNthChildSelector::Pattern(CssNthChildPattern {
                pattern_repeat: 2,
                offset: 3
            }))
        );
        assert_eq!(
            parse_nth_child_selector("2n"),
            Ok(CssNthChildSelector::Pattern(CssNthChildPattern {
                pattern_repeat: 2,
                offset: 0
            }))
        );
    }

    #[test]
    fn parse_nth_child_selector_empty_is_empty_nth_child_error() {
        assert_eq!(
            parse_nth_child_selector(""),
            Err(CssPseudoSelectorParseError::EmptyNthChild)
        );
        assert_eq!(
            parse_nth_child_selector("   \t\n "),
            Err(CssPseudoSelectorParseError::EmptyNthChild)
        );
        assert_eq!(
            parse_nth_child_pattern(""),
            Err(CssPseudoSelectorParseError::EmptyNthChild)
        );
    }

    /// `u32` boundaries: MAX parses, MAX+1 and negatives are rejected via
    /// `ParseIntError` rather than wrapping or panicking.
    #[test]
    fn parse_nth_child_selector_numeric_limits_saturate_into_errors() {
        assert_eq!(
            parse_nth_child_selector("4294967295"),
            Ok(CssNthChildSelector::Number(u32::MAX))
        );
        for overflow in [
            "4294967296",
            "18446744073709551616",
            "99999999999999999999999999",
            "-1",
            "-0",
        ] {
            assert!(
                parse_nth_child_selector(overflow).is_err(),
                "{overflow:?} must not parse as an nth-child index"
            );
        }
        // Huge digit runs must be rejected, not truncated -- and must terminate.
        let huge = "9".repeat(100_000);
        assert!(parse_nth_child_selector(&huge).is_err());
        let huge_repeat = format!("{}n+1", "9".repeat(100_000));
        assert!(parse_nth_child_pattern(&huge_repeat).is_err());
    }

    #[test]
    fn parse_nth_child_selector_float_and_non_finite_strings_are_rejected() {
        for v in ["NaN", "inf", "-inf", "1.5", "1e5", "0x2", "+2", " 2 n "] {
            let r = catch(|| parse_nth_child_selector(v));
            assert!(
                r.is_ok(),
                "parse_nth_child_selector({v:?}) panicked: {}",
                r.unwrap_err()
            );
        }
        assert!(parse_nth_child_selector("NaN").is_err());
        assert!(parse_nth_child_selector("inf").is_err());
        assert!(parse_nth_child_selector("1.5").is_err());
    }

    #[test]
    fn parse_nth_child_pattern_malformed_offsets_are_rejected() {
        // Trailing "+" with no offset.
        assert_eq!(
            parse_nth_child_pattern("2n+"),
            Err(CssPseudoSelectorParseError::InvalidNthChildPattern("2n+"))
        );
        assert!(parse_nth_child_pattern("2n+   ").is_err());
        assert!(parse_nth_child_pattern("2n+x").is_err());
        assert!(parse_nth_child_pattern("xn+1").is_err());
        // The `.split('n').next()` / `.split('+').next().unwrap()` pair must never
        // panic, no matter what the input looks like.
        for s in HOSTILE {
            let r = catch(|| parse_nth_child_pattern(s));
            assert!(
                r.is_ok(),
                "parse_nth_child_pattern({s:?}) panicked: {}",
                r.unwrap_err()
            );
        }
    }

    #[test]
    fn parse_nth_child_selector_unicode_never_panics() {
        for v in [
            "\u{1F600}",
            "\u{FF12}",
            "2\u{301}",
            "e\u{301}ven",
            "\u{4E2D}n+\u{6587}",
        ] {
            let r = catch(|| parse_nth_child_selector(v));
            assert!(
                r.is_ok(),
                "parse_nth_child_selector({v:?}) panicked: {}",
                r.unwrap_err()
            );
            assert!(
                parse_nth_child_selector(v).is_err(),
                "{v:?} is not a valid nth-child value"
            );
        }
    }

    // --- parse_css_path ---------------------------------------------------

    #[test]
    fn parse_css_path_valid_minimal() {
        // Positive control, mirrors the doc example on `parse_css_path`.
        assert_eq!(
            parse_css_path("* div #my_id > .class:nth-child(2)"),
            Ok(CssPath {
                selectors: vec![
                    CssPathSelector::Global,
                    CssPathSelector::Type(NodeTypeTag::from_str("div").unwrap()),
                    CssPathSelector::Children,
                    CssPathSelector::Id("my_id".to_string().into()),
                    CssPathSelector::DirectChildren,
                    CssPathSelector::Class("class".to_string().into()),
                    CssPathSelector::PseudoSelector(CssPathPseudoSelector::NthChild(
                        CssNthChildSelector::Number(2)
                    )),
                ]
                .into()
            })
        );
        assert_eq!(
            parse_css_path("div"),
            Ok(CssPath {
                selectors: vec![CssPathSelector::Type(NodeTypeTag::from_str("div").unwrap())]
                    .into()
            })
        );
    }

    #[test]
    fn parse_css_path_empty_and_whitespace_are_empty_path_errors() {
        assert_eq!(parse_css_path(""), Err(CssPathParseError::EmptyPath));
        assert_eq!(parse_css_path("   "), Err(CssPathParseError::EmptyPath));
        assert_eq!(parse_css_path("\t\r\n "), Err(CssPathParseError::EmptyPath));
        // An unknown type tag is now a hard error (Selectors L4: an invalid simple
        // selector invalidates the selector) rather than being silently dropped into an
        // empty path. See parse_css_path_unknown_type_tag_is_not_silently_dropped.
        assert!(matches!(
            parse_css_path("definitelynotatag"),
            Err(CssPathParseError::NodeTypeTag(_))
        ));
    }

    #[test]
    fn parse_css_path_garbage_and_unicode_never_panic() {
        let long = "div ".repeat(50_000);
        let brackets = "[".repeat(10_000);
        let braces = "{".repeat(10_000);
        let mut inputs: Vec<&str> = HOSTILE.to_vec();
        inputs.push(&long);
        inputs.push(&brackets);
        inputs.push(&braces);
        inputs.push("div;garbage");
        inputs.push("div }");
        inputs.push(":::::");
        inputs.push("\u{1F600} > \u{4E2D}\u{6587}");

        for input in inputs {
            let r = catch(|| parse_css_path(input));
            assert!(
                r.is_ok(),
                "parse_css_path({:.40?}) panicked: {}",
                input,
                r.unwrap_err()
            );
        }
    }

    #[test]
    fn parse_css_path_rejects_block_tokens() {
        // `{` / `}` are not path tokens; they must not silently produce a path.
        for input in ["div { }", "div {", "}"] {
            assert!(
                parse_css_path(input).is_err(),
                "{input:?} contains block tokens and must not parse as a path"
            );
        }
    }

    #[test]
    fn parse_css_path_unknown_pseudo_selector_is_an_error() {
        assert!(parse_css_path("div:definitelynotapseudo").is_err());
        assert!(parse_css_path(".x:nth-child(notanumber)").is_err());
    }

    /// Verifies that unknown type selectors in `parse_css_path` fail instead of leaving a
    /// dangling descendant combinator.
    #[test]
    fn parse_css_path_unknown_type_tag_is_not_silently_dropped() {
        let parsed = parse_css_path("div definitelynotatag");
        if let Ok(path) = &parsed {
            let selectors = path.selectors.as_slice();
            assert!(
                !matches!(
                    selectors.last(),
                    Some(
                        CssPathSelector::Children
                            | CssPathSelector::DirectChildren
                            | CssPathSelector::AdjacentSibling
                            | CssPathSelector::GeneralSibling
                    )
                ),
                "BUG: the unknown type tag was dropped, leaving a dangling combinator; `div \
                 definitelynotatag` now matches every descendant of div. selectors = {selectors:?}"
            );
        }
    }

    // --- parse_media_conditions / parse_media_feature ---------------------

    #[test]
    fn parse_media_conditions_valid_minimal() {
        assert_eq!(
            parse_media_conditions("screen"),
            vec![DynamicSelector::Media(MediaType::Screen)]
        );
        assert_eq!(
            parse_media_conditions("PRINT"),
            vec![DynamicSelector::Media(MediaType::Print)]
        );
        assert_eq!(
            parse_media_conditions("all"),
            vec![DynamicSelector::Media(MediaType::All)]
        );
    }

    #[test]
    fn parse_media_conditions_parenthesised_and_compound() {
        let conds = parse_media_conditions("(min-width: 800px)");
        assert_eq!(conds.len(), 1);
        match &conds[0] {
            DynamicSelector::ViewportWidth(r) => {
                assert_eq!(r.min(), Some(800.0));
                assert_eq!(r.max(), None);
            }
            other => panic!("expected ViewportWidth, got {other:?}"),
        }

        let conds = parse_media_conditions("screen and (max-width: 600px)");
        assert_eq!(
            conds.len(),
            2,
            "compound query should yield both conditions"
        );
        assert_eq!(conds[0], DynamicSelector::Media(MediaType::Screen));
        match &conds[1] {
            DynamicSelector::ViewportWidth(r) => {
                assert_eq!(r.min(), None);
                assert_eq!(r.max(), Some(600.0));
            }
            other => panic!("expected ViewportWidth, got {other:?}"),
        }
    }

    #[test]
    fn parse_media_conditions_empty_and_garbage_yield_no_conditions() {
        for input in [
            "",
            "   ",
            "((((",
            "))))",
            "\u{1F600}",
            "and",
            "(",
            ")",
            "()",
        ] {
            let r = catch(|| parse_media_conditions(input));
            match r {
                Ok(conds) => assert!(
                    conds.is_empty(),
                    "{input:?} should not produce media conditions, got {conds:?}"
                ),
                Err(msg) => panic!("parse_media_conditions({input:?}) panicked: {msg}"),
            }
        }
    }

    #[test]
    fn parse_media_conditions_extremely_long_and_deeply_nested_terminate() {
        let nested = format!("({})", "(".repeat(10_000));
        let r = catch(|| parse_media_conditions(&nested));
        assert!(
            r.is_ok(),
            "deeply nested media query panicked: {}",
            r.unwrap_err()
        );

        let long = "screen and ".repeat(20_000);
        let r = catch(|| parse_media_conditions(&long));
        assert!(
            r.is_ok(),
            "very long media query panicked: {}",
            r.unwrap_err()
        );
    }

    #[test]
    fn parse_media_feature_known_features() {
        assert_eq!(
            parse_media_feature("orientation: portrait"),
            Some(DynamicSelector::Orientation(OrientationType::Portrait))
        );
        assert_eq!(
            parse_media_feature("orientation: LANDSCAPE"),
            Some(DynamicSelector::Orientation(OrientationType::Landscape))
        );
        assert_eq!(
            parse_media_feature("prefers-color-scheme: dark"),
            Some(DynamicSelector::Mode(crate::dynamic_selector::ModeCondition::Dark))
        );
        assert_eq!(
            parse_media_feature("prefers-reduced-motion: reduce"),
            Some(DynamicSelector::PrefersReducedMotion(BoolCondition::True))
        );
        assert_eq!(
            parse_media_feature("prefers-contrast: more"),
            Some(DynamicSelector::PrefersHighContrast(BoolCondition::True))
        );
        // Keys are matched case-insensitively.
        assert!(parse_media_feature("MIN-WIDTH: 800px").is_some());
    }

    #[test]
    fn parse_media_feature_malformed_returns_none() {
        for input in [
            "",
            "   ",
            "nocolon",
            "min-width:",
            "min-width: ",
            "min-width: abc",
            ": 800px",
            "unknown-feature: 800px",
            "orientation: sideways",
            "\u{1F600}: \u{1F600}",
        ] {
            let r = catch(|| parse_media_feature(input));
            match r {
                Ok(v) => assert!(v.is_none(), "{input:?} should be rejected, got {v:?}"),
                Err(msg) => panic!("parse_media_feature({input:?}) panicked: {msg}"),
            }
        }
    }

    /// Verifies that `min-width: NaN` is rejected instead of turning into an unbounded
    /// `MinMaxRange` wildcard.
    #[test]
    fn parse_media_feature_nan_width_does_not_erase_the_constraint() {
        for feature in ["min-width: NaN", "min-width: NaNpx", "max-width: nan"] {
            match parse_media_feature(feature) {
                None => {} // acceptable: the feature was rejected outright
                Some(DynamicSelector::ViewportWidth(r)) => {
                    assert!(
                        r.min().is_some() || r.max().is_some(),
                        "BUG: {feature:?} parsed into a ViewportWidth with no bounds at all (the \
                         NaN collided with MinMaxRange's `absent` sentinel), so the media query \
                         silently matches every viewport"
                    );
                }
                Some(other) => panic!("unexpected selector for {feature:?}: {other:?}"),
            }
        }
    }

    // --- parse_px_value ---------------------------------------------------

    #[test]
    fn parse_px_value_valid_minimal() {
        assert_eq!(parse_px_value("800px"), Some(800.0));
        assert_eq!(parse_px_value("800"), Some(800.0));
        assert_eq!(parse_px_value("  800px  "), Some(800.0));
        assert_eq!(parse_px_value("0"), Some(0.0));
        assert_eq!(parse_px_value("1.5px"), Some(1.5));
        assert_eq!(parse_px_value("-10px"), Some(-10.0));
    }

    #[test]
    fn parse_px_value_malformed_returns_none() {
        for input in [
            "",
            "   ",
            "px",
            "abc",
            "8 0 0",
            "800pxx",
            "\u{1F600}",
            "800%",
            "--",
        ] {
            let r = catch(|| parse_px_value(input));
            match r {
                Ok(v) => assert!(v.is_none(), "{input:?} should be rejected, got {v:?}"),
                Err(msg) => panic!("parse_px_value({input:?}) panicked: {msg}"),
            }
        }
    }

    /// f32 range boundaries: overflow saturates to +/-inf and underflow to zero
    /// (`f32::from_str` behavior) without panicking.
    #[test]
    fn parse_px_value_overflow_and_underflow_saturate_without_panicking() {
        assert_eq!(parse_px_value("-0"), Some(-0.0));
        assert_eq!(parse_px_value("1e-50"), Some(0.0));
        assert_eq!(parse_px_value("3.4e38px"), Some(3.4e38));

        // `parse_px_value` rejects non-finite results like `"1e39px"` so infinities cannot
        // collide with `MinMaxRange`'s `NaN` sentinel.
        assert_eq!(parse_px_value("1e39px"), None);

        let huge_digits = "9".repeat(100_000);
        let r = catch(|| parse_px_value(&huge_digits));
        assert!(
            r.is_ok(),
            "a 100k-digit number panicked: {}",
            r.unwrap_err()
        );
    }

    /// Verifies that `parse_px_value` rejects non-finite floats (`NaN`, `inf`, `infinity`).
    #[test]
    fn parse_px_value_rejects_non_finite_values() {
        for input in [
            "NaN", "nan", "inf", "-inf", "infinity", "NaNpx", "infpx", "-infpx",
        ] {
            if let Some(px) = parse_px_value(input) {
                assert!(
                    px.is_finite(),
                    "BUG: parse_px_value({input:?}) returned the non-finite value {px}; a \
                     non-finite length is not valid CSS and collides with MinMaxRange's NaN \
                     `absent` sentinel"
                );
            }
        }
    }

    // --- parse_ratio_value ------------------------------------------------

    #[test]
    fn parse_ratio_value_valid_minimal() {
        let r = parse_ratio_value("16/9").expect("16/9 should parse");
        assert!((r - (16.0 / 9.0)).abs() < 1e-6, "16/9 parsed as {r}");
        let r = parse_ratio_value("1.777").expect("bare float should parse");
        assert!((r - 1.777).abs() < 1e-6);
        let r = parse_ratio_value("  16 / 9  ").expect("whitespace should be trimmed");
        assert!((r - (16.0 / 9.0)).abs() < 1e-6);
    }

    #[test]
    fn parse_ratio_value_division_by_zero_is_rejected() {
        // Both +0.0 and -0.0 denominators must be caught by the `den == 0.0` guard.
        assert_eq!(parse_ratio_value("1/0"), None);
        assert_eq!(parse_ratio_value("1/-0"), None);
        assert_eq!(parse_ratio_value("0/0"), None);
        assert_eq!(parse_ratio_value("16/0.0"), None);
    }

    #[test]
    fn parse_ratio_value_malformed_returns_none() {
        for input in [
            "",
            "   ",
            "/",
            "16/",
            "/9",
            "a/b",
            "1/2/3",
            "\u{1F600}",
            "16:9",
        ] {
            let r = catch(|| parse_ratio_value(input));
            match r {
                Ok(v) => assert!(v.is_none(), "{input:?} should be rejected, got {v:?}"),
                Err(msg) => panic!("parse_ratio_value({input:?}) panicked: {msg}"),
            }
        }
    }

    /// Verifies that `parse_ratio_value` never returns `NaN` on non-finite operands like `inf/inf` or `1/NaN`.
    #[test]
    fn parse_ratio_value_never_returns_nan() {
        for input in ["NaN", "inf/inf", "NaN/1", "1/NaN", "-inf/inf", "inf/-inf"] {
            if let Some(r) = parse_ratio_value(input) {
                assert!(
                    !r.is_nan(),
                    "BUG: parse_ratio_value({input:?}) returned NaN, which MinMaxRange reads back \
                     as `no bound` -- the aspect-ratio query silently matches everything"
                );
            }
        }
    }

    #[test]
    fn parse_ratio_value_extremely_long_input_terminates() {
        let huge = format!("{}/{}", "9".repeat(50_000), "9".repeat(50_000));
        let r = catch(|| parse_ratio_value(&huge));
        assert!(r.is_ok(), "huge ratio panicked: {}", r.unwrap_err());
    }

    // --- parse_container_conditions / parse_container_feature -------------

    #[test]
    fn parse_container_conditions_valid_minimal() {
        // Bare name.
        assert_eq!(
            parse_container_conditions("sidebar"),
            vec![DynamicSelector::ContainerName(AzString::from(
                "sidebar".to_string()
            ))]
        );

        // Anonymous query.
        let conds = parse_container_conditions("(min-width: 400px)");
        assert_eq!(conds.len(), 1);
        match &conds[0] {
            DynamicSelector::ContainerWidth(r) => {
                assert_eq!(r.min(), Some(400.0));
                assert_eq!(r.max(), None);
            }
            other => panic!("expected ContainerWidth, got {other:?}"),
        }

        // Named query -> name + condition.
        let conds = parse_container_conditions("sidebar (min-width: 400px)");
        assert_eq!(conds.len(), 2);
        assert_eq!(
            conds[0],
            DynamicSelector::ContainerName(AzString::from("sidebar".to_string()))
        );
        assert!(matches!(conds[1], DynamicSelector::ContainerWidth(_)));
    }

    #[test]
    fn parse_container_conditions_empty_and_garbage_never_panic() {
        assert!(parse_container_conditions("").is_empty());
        assert!(parse_container_conditions("   ").is_empty());

        let nested = "(".repeat(10_000);
        let long = "a".repeat(200_000);
        let mut inputs: Vec<&str> = HOSTILE.to_vec();
        inputs.push(&nested);
        inputs.push(&long);

        for input in inputs {
            let r = catch(|| parse_container_conditions(input));
            assert!(
                r.is_ok(),
                "parse_container_conditions({:.40?}) panicked: {}",
                input,
                r.unwrap_err()
            );
        }
    }

    #[test]
    fn parse_container_feature_malformed_returns_none() {
        for input in [
            "",
            "   ",
            "nocolon",
            "min-width:",
            "min-width: abc",
            "unknown: 1px",
        ] {
            let r = catch(|| parse_container_feature(input));
            match r {
                Ok(v) => assert!(v.is_none(), "{input:?} should be rejected, got {v:?}"),
                Err(msg) => panic!("parse_container_feature({input:?}) panicked: {msg}"),
            }
        }
        assert!(parse_container_feature("min-height: 400px").is_some());
        assert!(parse_container_feature("MAX-WIDTH: 400px").is_some());
    }

    // --- parse_theme_condition / parse_lang_condition ---------------------

    #[test]
    fn parse_theme_condition_valid_minimal() {
        for input in [
            "dark",
            "(dark)",
            "DARK",
            "\"dark\"",
            "'dark'",
            "(\"dark\")",
            "  dark  ",
        ] {
            assert_eq!(
                parse_theme_condition(input),
                Some(DynamicSelector::Mode(crate::dynamic_selector::ModeCondition::Dark)),
                "theme {input:?} should resolve to Dark"
            );
        }
        assert_eq!(
            parse_theme_condition("light"),
            Some(DynamicSelector::Mode(crate::dynamic_selector::ModeCondition::Light))
        );
    }

    /// Any other plain name is an APP theme (`@theme(sepia)`), not garbage:
    /// it is live when the app's theme is `sepia`.
    #[test]
    fn parse_theme_condition_takes_any_name_as_an_app_theme() {
        assert!(matches!(
            parse_theme_condition("sepia"),
            Some(DynamicSelector::Theme(ThemeCondition::Custom(ref n))) if n.as_str() == "sepia"
        ));
    }

    #[test]
    fn parse_theme_condition_garbage_returns_none() {
        for input in [
            "",
            "   ",
            "(",
            ")",
            "()",
            "\u{1F600}",
            "dark light",
            "\"dark",
        ] {
            let r = catch(|| parse_theme_condition(input));
            match r {
                Ok(v) => assert!(v.is_none(), "theme {input:?} should be rejected, got {v:?}"),
                Err(msg) => panic!("parse_theme_condition({input:?}) panicked: {msg}"),
            }
        }
    }

    #[test]
    fn parse_lang_condition_valid_minimal() {
        for input in ["de-DE", "(de-DE)", "(\"de-DE\")", "('de-DE')", "  de-DE  "] {
            assert_eq!(
                parse_lang_condition(input),
                Some(DynamicSelector::Language(LanguageCondition::Prefix(
                    AzString::from("de-DE".to_string())
                ))),
                "lang {input:?} should resolve to Prefix(de-DE)"
            );
        }
    }

    #[test]
    fn parse_lang_condition_empty_returns_none() {
        for input in ["", "   ", "()", "(  )", "( )"] {
            assert_eq!(
                parse_lang_condition(input),
                None,
                "empty lang {input:?} must not produce a condition"
            );
        }
    }

    #[test]
    fn parse_lang_condition_unicode_and_long_input_never_panic() {
        let long = "a".repeat(200_000);
        let mut inputs: Vec<&str> = HOSTILE.to_vec();
        inputs.push(&long);
        for input in inputs {
            let r = catch(|| parse_lang_condition(input));
            assert!(
                r.is_ok(),
                "parse_lang_condition({:.40?}) panicked: {}",
                input,
                r.unwrap_err()
            );
        }
    }

    // --- css variables ----------------------------------------------------

    #[test]
    fn parse_css_variable_brace_contents_valid_minimal() {
        assert_eq!(
            parse_css_variable_brace_contents("--main-bg-col"),
            Some(("main-bg-col", None))
        );
        let (name, default) = parse_css_variable_brace_contents("--main-bg-col, blue")
            .expect("var with default should parse");
        assert_eq!(name, "main-bg-col");
        // NOTE: the default is returned *untrimmed* (" blue"); `parse_css_property`
        // trims it later, so assert on the trimmed form to stay fix-stable.
        assert_eq!(default.map(str::trim), Some("blue"));
    }

    #[test]
    fn parse_css_variable_brace_contents_rejects_non_variables() {
        for input in [
            "",
            "   ",
            "main-bg-col",
            "-main-bg-col",
            "blue",
            "\u{1F600}",
            ",",
        ] {
            assert_eq!(
                parse_css_variable_brace_contents(input),
                None,
                "{input:?} is not a `--` prefixed CSS variable"
            );
        }
    }

    /// The function slices `&var_name[2..]` after a `starts_with("--")` check.
    /// `--` is ASCII, so byte 2 is always a char boundary even when the variable
    /// name itself is multi-byte.
    #[test]
    fn parse_css_variable_brace_contents_multibyte_name_does_not_split_a_char() {
        assert_eq!(
            parse_css_variable_brace_contents("--\u{1F600}"),
            Some(("\u{1F600}", None))
        );
        // An empty name after `--` is currently accepted; assert only that it is safe.
        let r = catch(|| parse_css_variable_brace_contents("--"));
        assert!(r.is_ok(), "`--` panicked: {}", r.unwrap_err());
    }

    #[test]
    fn check_if_value_is_css_var_recognises_var_syntax() {
        // Not a var() at all.
        assert!(check_if_value_is_css_var("100px").is_none());
        assert!(check_if_value_is_css_var("").is_none());
        assert!(check_if_value_is_css_var("calc(1px + 2px)").is_none());

        // A `var()` without a fallback returns `None` so the cascade uses the initial value.
        match check_if_value_is_css_var("var(--main-bg-color)") {
            Some(Ok((id, fallback))) => {
                assert_eq!(id, "main-bg-color");
                assert_eq!(fallback, None);
            }
            other => panic!("expected Some(Ok(..)), got {other:?}"),
        }

        // A var() with a fallback returns it.
        match check_if_value_is_css_var("var(--w, 100px)") {
            Some(Ok((id, fallback))) => {
                assert_eq!(id, "w");
                assert_eq!(fallback.map(str::trim), Some("100px"));
            }
            other => panic!("expected Some(Ok(..)), got {other:?}"),
        }

        // Only standalone `var()` calls match; trailing tokens or chained calls do not match.
        assert!(check_if_value_is_css_var("var(--a) 1px").is_none());
        // A name is one ident: `var(--a) var(--b)` is not a reference to a
        // variable called `a) var(--b`.
        assert!(matches!(
            check_if_value_is_css_var("var(--a) var(--b)"),
            None | Some(Err(_))
        ));

        // Malformed brace contents surface as an error, not a panic and not a None.
        assert!(matches!(
            check_if_value_is_css_var("var(nonsense)"),
            Some(Err(CssParseErrorInner::DynamicCssParseError(
                DynamicCssParseError::InvalidBraceContents(_)
            )))
        ));
        assert!(matches!(
            check_if_value_is_css_var("var()"),
            Some(Err(CssParseErrorInner::DynamicCssParseError(
                DynamicCssParseError::InvalidBraceContents(_)
            )))
        ));
    }

    #[test]
    fn check_if_value_is_css_var_hostile_input_never_panics() {
        let long = format!("var(--{})", "x".repeat(100_000));
        let nested = format!("var({})", "(".repeat(10_000));
        let mut inputs: Vec<&str> = HOSTILE.to_vec();
        inputs.push(&long);
        inputs.push(&nested);
        inputs.push("var(");
        inputs.push("var)");
        inputs.push("var((--x))");

        for input in inputs {
            let r = catch(|| check_if_value_is_css_var(input).is_some());
            assert!(
                r.is_ok(),
                "check_if_value_is_css_var({:.40?}) panicked: {}",
                input,
                r.unwrap_err()
            );
        }
    }

    // --- parse_declaration_resilient / parse_css_declaration --------------

    #[test]
    fn parse_css_declaration_valid_minimal() {
        let km = key_map();
        let mut warnings = Vec::new();
        let mut declarations = Vec::new();
        let r = parse_css_declaration(
            "width",
            "100px",
            loc(0, 0),
            &km,
            &mut warnings,
            &mut declarations,
        );
        assert_eq!(r, Ok(()));
        assert_eq!(declarations.len(), 1);
        assert!(matches!(declarations[0], CssDeclaration::Static(_)));
        assert!(warnings.is_empty());
    }

    #[test]
    fn parse_css_declaration_unknown_key_is_downgraded_to_a_warning() {
        let km = key_map();
        let mut warnings = Vec::new();
        let mut declarations = Vec::new();
        // Documented contract: an unknown key is a warning, not a hard error, so the
        // caller can keep processing the rest of the block.
        let r = parse_css_declaration(
            "definitely-not-a-property",
            "1",
            loc(0, 0),
            &km,
            &mut warnings,
            &mut declarations,
        );
        assert_eq!(r, Ok(()));
        assert!(declarations.is_empty());
        assert_eq!(warnings.len(), 1);
        assert!(matches!(
            warnings[0].warning,
            CssParseWarnMsgInner::UnsupportedKeyValuePair { .. }
        ));
    }

    #[test]
    fn parse_css_declaration_bad_value_is_a_hard_error() {
        let km = key_map();
        let mut warnings = Vec::new();
        let mut declarations = Vec::new();
        let r = parse_css_declaration(
            "width",
            "definitely-not-a-length",
            loc(0, 0),
            &km,
            &mut warnings,
            &mut declarations,
        );
        assert!(
            r.is_err(),
            "a known key with an unparseable value must error"
        );
        assert!(declarations.is_empty());
    }

    #[test]
    fn parse_declaration_resilient_var_on_shorthand_is_rejected() {
        let km = key_map();
        // `margin` is a shorthand; `var()` on it is ambiguous and must be refused.
        let r = parse_declaration_resilient("margin", "var(--m)", loc(0, 0), &km);
        assert!(
            matches!(r, Err(CssParseErrorInner::VarOnShorthandProperty { .. })),
            "expected VarOnShorthandProperty, got {r:?}"
        );
    }

    #[test]
    fn parse_declaration_resilient_var_on_normal_property_becomes_dynamic() {
        let km = key_map();
        let decls = parse_declaration_resilient("width", "var(--w, 100px)", loc(0, 0), &km)
            .expect("var() on a non-shorthand property should parse");
        assert_eq!(decls.len(), 1);
        match &decls[0] {
            CssDeclaration::Dynamic(DynamicCssProperty { dynamic_id, .. }) => {
                assert_eq!(dynamic_id.as_str(), "w");
            }
            other => panic!("expected a Dynamic declaration, got {other:?}"),
        }
    }

    #[test]
    fn a_var_fallback_chain_is_one_dynamic_reference() {
        let km = key_map();
        let decls = parse_declaration_resilient(
            "width",
            "var(--a, var(--b, 100px))",
            loc(0, 0),
            &km,
        )
        .expect("a fallback that is itself a var() parses");
        assert_eq!(decls.len(), 1);
        let CssDeclaration::Dynamic(d) = &decls[0] else {
            panic!("expected a Dynamic declaration, got {decls:?}");
        };
        assert_eq!(d.dynamic_id.as_str(), "a,b", "tried in order");
        assert_eq!(d.var_names().collect::<Vec<_>>(), vec!["a", "b"]);
        assert_eq!(
            d.default_value,
            crate::props::property::parse_css_property(CssPropertyType::Width, "100px").unwrap(),
            "the innermost literal is the fallback"
        );
    }

    #[test]
    fn a_var_without_a_fallback_defaults_to_the_initial_value() {
        let km = key_map();
        let decls = parse_declaration_resilient("width", "var(--w)", loc(0, 0), &km)
            .expect("a var() without a fallback still parses");
        let CssDeclaration::Dynamic(d) = &decls[0] else {
            panic!("expected a Dynamic declaration, got {decls:?}");
        };
        assert_eq!(d.default_value, CssProperty::initial(CssPropertyType::Width));
    }

    #[test]
    fn var_on_a_shorthand_with_one_longhand_is_accepted() {
        // `background-color` expands to one longhand; `background` sets both content and color
        // from the variable.
        let km = key_map();
        for (key, types) in [
            ("background-color", &[CssPropertyType::BackgroundColor][..]),
            (
                "background",
                &[CssPropertyType::BackgroundContent, CssPropertyType::BackgroundColor][..],
            ),
        ] {
            let decls = parse_declaration_resilient(key, "var(--bg, #ff0000)", loc(0, 0), &km)
                .unwrap_or_else(|e| panic!("{key}: {e:?}"));
            assert_eq!(decls.len(), types.len(), "{key}");
            for (decl, ty) in decls.iter().zip(types) {
                let CssDeclaration::Dynamic(d) = decl else {
                    panic!("{key}: expected a Dynamic declaration, got {decls:?}");
                };
                assert_eq!(d.default_value.get_type(), *ty, "{key}");
            }
        }
        // Without a fallback: each longhand's initial value.
        let decls = parse_declaration_resilient("background", "var(--bg)", loc(0, 0), &km)
            .expect("parses");
        let defaults: Vec<_> = decls
            .iter()
            .map(|d| match d {
                CssDeclaration::Dynamic(d) => d.default_value.clone(),
                other => panic!("expected a Dynamic declaration, got {other:?}"),
            })
            .collect();
        assert_eq!(
            defaults,
            [
                CssProperty::initial(CssPropertyType::BackgroundContent),
                CssProperty::initial(CssPropertyType::BackgroundColor),
            ]
        );
    }

    #[test]
    fn parse_declaration_resilient_hostile_key_value_pairs_never_panic() {
        let km = key_map();
        let long = "x".repeat(100_000);
        let mut inputs: Vec<&str> = HOSTILE.to_vec();
        inputs.push(&long);

        for key in &inputs {
            for value in &inputs {
                let r = catch(|| parse_declaration_resilient(key, value, loc(0, 0), &km).is_ok());
                assert!(
                    r.is_ok(),
                    "parse_declaration_resilient({:.30?}, {:.30?}) panicked: {}",
                    key,
                    value,
                    r.unwrap_err()
                );
            }
        }
    }

    #[test]
    fn parse_declaration_resilient_empty_key_is_an_unknown_property() {
        let km = key_map();
        assert!(matches!(
            parse_declaration_resilient("", "", loc(0, 0), &km),
            Err(CssParseErrorInner::UnknownPropertyKey("", ""))
        ));
    }

    // numeric -> overflow / NaN / saturation / limits

    #[test]
    fn get_line_column_from_error_representative_values() {
        let css = "div {\n    width: 100px;\n}";
        // Position 0 and 1 both clamp to offset 0 via `saturating_sub(1)`.
        assert_eq!(
            ErrorLocation { original_pos: 0 }.get_line_column_from_error(css),
            (0, 0)
        );
        let (line, _col) = ErrorLocation { original_pos: 12 }.get_line_column_from_error(css);
        assert_eq!(line, 2, "byte 11 is on the second line");
    }

    #[test]
    fn get_line_column_from_error_empty_css_does_not_panic() {
        let r = catch(|| ErrorLocation { original_pos: 0 }.get_line_column_from_error(""));
        assert_eq!(r, Ok((0, 0)));
    }

    /// The column arithmetic (`error_location - total_characters.saturating_sub(2)`)
    /// is an unchecked subtraction; newline-heavy inputs are the worst case for it.
    #[test]
    fn get_line_column_from_error_newline_heavy_input_does_not_underflow() {
        let newlines = "\n".repeat(1_000);
        let crlf = "\r\n".repeat(1_000);
        for css in [newlines.as_str(), crlf.as_str()] {
            for pos in [1_usize, 2, 3, 500, css.len()] {
                let r =
                    catch(|| ErrorLocation { original_pos: pos }.get_line_column_from_error(css));
                assert!(
                    r.is_ok(),
                    "get_line_column_from_error(pos={pos}) underflowed/panicked: {}",
                    r.unwrap_err()
                );
            }
        }
    }

    /// Verifies that out-of-range `original_pos` values clamp instead of panicking.
    #[test]
    fn get_line_column_from_error_out_of_range_pos_does_not_panic() {
        let css = "div {}";
        for pos in [css.len() + 2, 999, usize::MAX] {
            if let Err(msg) =
                catch(|| ErrorLocation { original_pos: pos }.get_line_column_from_error(css))
            {
                panic!(
                    "BUG: get_line_column_from_error panicked for original_pos={pos} on a {}-byte \
                     string (unchecked `css_string[0..error_location]` slice); it should clamp \
                     instead: {msg}",
                    css.len()
                );
            }
        }
    }

    /// Verifies that `original_pos = css.len()` at the end of multibyte UTF-8 CSS clamps cleanly
    /// to a char boundary.
    #[test]
    fn get_line_column_from_error_at_end_of_unicode_css_does_not_panic() {
        // "a\u{1F600}" is 5 bytes; the only char boundaries are 0, 1 and 5.
        let css = "a\u{1F600}";
        assert_eq!(css.len(), 5);
        let pos = css.len(); // -> error_location == 4, which is mid-emoji
        if let Err(msg) =
            catch(|| ErrorLocation { original_pos: pos }.get_line_column_from_error(css))
        {
            panic!(
                "BUG: get_line_column_from_error panicked at end-of-stream (original_pos={pos}) \
                 because the CSS ends with a multi-byte char and `original_pos - 1` splits it: \
                 {msg}"
            );
        }
    }

    // getters / predicates -> invariants

    #[test]
    fn get_error_string_returns_the_trimmed_slice_between_start_and_end() {
        let css = "div { width: 100px; }";
        let err = CssParseError {
            css_string: css,
            error: CssParseErrorInner::MalformedCss,
            location: loc(6, 18),
        };
        assert_eq!(err.get_error_string(), "width: 100px");

        // An empty range yields an empty string rather than panicking.
        let err = CssParseError {
            css_string: css,
            error: CssParseErrorInner::MalformedCss,
            location: loc(0, 0),
        };
        assert_eq!(err.get_error_string(), "");
    }

    /// Verifies that `get_error_string` clamps out-of-range, reversed, and mid-character spans.
    #[test]
    fn get_error_string_invalid_location_does_not_panic() {
        let cases: [(&str, ErrorLocationRange, &str); 3] = [
            ("div", loc(0, 99), "end past the end of the string"),
            ("div", loc(2, 1), "reversed range (start > end)"),
            ("a\u{1F600}", loc(0, 4), "end inside a multi-byte char"),
        ];
        for (css, location, why) in cases {
            let err = CssParseError {
                css_string: css,
                error: CssParseErrorInner::MalformedCss,
                location,
            };
            if let Err(msg) = catch(|| err.get_error_string().to_string()) {
                panic!(
                    "BUG: get_error_string panicked on an invalid location ({why}) instead of \
                     returning an empty/clamped slice: {msg}"
                );
            }
        }
    }

    // --- serializer: Display for CssParseError ----------------------------

    #[test]
    fn display_of_css_parse_error_is_non_empty_and_well_formed() {
        let css = "div { width: 100px; }";
        let err = CssParseError {
            css_string: css,
            error: CssParseErrorInner::MalformedCss,
            location: loc(6, 18),
        };
        let s = format!("{err}");
        assert!(!s.is_empty());
        assert!(s.contains("start: line"), "missing start location: {s}");
        assert!(s.contains("end: line"), "missing end location: {s}");
        assert!(s.contains("width: 100px"), "missing offending text: {s}");
        assert!(s.contains("Malformed Css"), "missing reason: {s}");
    }

    #[test]
    fn display_of_css_parse_error_on_zero_value_does_not_panic() {
        let err = CssParseError {
            css_string: "",
            error: CssParseErrorInner::UnclosedBlock,
            location: ErrorLocationRange::default(),
        };
        let r = catch(|| format!("{err}"));
        match r {
            Ok(s) => assert!(!s.is_empty(), "Display produced an empty string"),
            Err(msg) => panic!("Display panicked on a zero-valued CssParseError: {msg}"),
        }
    }

    /// Verifies that formatting `CssParseError` on CSS ending in a multibyte UTF-8 char does not panic.
    #[test]
    fn display_of_css_parse_error_with_unicode_css_does_not_panic() {
        let css = "p{}\u{1F600}"; // 7 bytes; boundaries at 0..=3 and 7
        let err = CssParseError {
            css_string: css,
            error: CssParseErrorInner::MalformedCss,
            location: loc(0, css.len()),
        };
        if let Err(msg) = catch(|| format!("{err}")) {
            panic!(
                "BUG: Display for CssParseError panicked while formatting an error whose CSS ends \
                 in a multi-byte char (unchecked slicing in get_line_column_from_error / \
                 get_error_string): {msg}"
            );
        }
    }

    #[test]
    fn display_of_error_and_warning_inners_is_never_empty() {
        let km = key_map();
        let margin =
            CombinedCssPropertyType::from_str("margin", &km).expect("margin is a shorthand");

        let inners: Vec<CssParseErrorInner<'_>> = vec![
            CssParseErrorInner::ParseError(CssSyntaxError::UnknownToken(CssSyntaxErrorPos {
                row: usize::MAX,
                col: usize::MAX,
            })),
            CssParseErrorInner::UnclosedBlock,
            CssParseErrorInner::MalformedCss,
            CssParseErrorInner::DynamicCssParseError(DynamicCssParseError::InvalidBraceContents(
                "",
            )),
            CssParseErrorInner::PseudoSelectorParseError(
                CssPseudoSelectorParseError::EmptyNthChild,
            ),
            CssParseErrorInner::NodeTypeTag(NodeTypeTagParseError::Invalid("")),
            CssParseErrorInner::UnknownPropertyKey("", ""),
            CssParseErrorInner::VarOnShorthandProperty {
                key: margin,
                value: "",
            },
        ];

        for inner in &inners {
            let s = format!("{inner}");
            assert!(!s.is_empty(), "empty Display for {inner:?}");
        }

        let warnings = vec![
            CssParseWarnMsgInner::UnsupportedKeyValuePair { key: "", value: "" },
            CssParseWarnMsgInner::ParseError(CssParseErrorInner::MalformedCss),
            CssParseWarnMsgInner::SkippedRule {
                selector: None,
                error: CssParseErrorInner::UnclosedBlock,
            },
            CssParseWarnMsgInner::SkippedDeclaration {
                key: "",
                value: "",
                error: CssParseErrorInner::MalformedCss,
            },
            CssParseWarnMsgInner::MalformedStructure { message: "" },
        ];
        for w in &warnings {
            assert!(!format!("{w}").is_empty(), "empty Display for {w:?}");
        }
    }

    // round-trip -> to_contained() == to_shared()

    #[test]
    fn css_pseudo_selector_parse_error_round_trips() {
        let cases = vec![
            CssPseudoSelectorParseError::EmptyNthChild,
            CssPseudoSelectorParseError::UnknownSelector("blah", None),
            CssPseudoSelectorParseError::UnknownSelector("blah", Some("3")),
            CssPseudoSelectorParseError::InvalidNthChildPattern("2x+1"),
            CssPseudoSelectorParseError::InvalidNthChild("x".parse::<u32>().unwrap_err()),
            CssPseudoSelectorParseError::InvalidNthChild(
                "99999999999999999999".parse::<u32>().unwrap_err(),
            ),
            // Empty / extreme payloads.
            CssPseudoSelectorParseError::UnknownSelector("", Some("")),
        ];
        for case in &cases {
            assert_eq!(
                &case.to_contained().to_shared(),
                case,
                "round-trip changed the value"
            );
        }
    }

    #[test]
    fn dynamic_css_parse_error_round_trips() {
        let simple = DynamicCssParseError::InvalidBraceContents("--x, blue");
        assert_eq!(&simple.to_contained().to_shared(), &simple);

        let empty = DynamicCssParseError::InvalidBraceContents("");
        assert_eq!(&empty.to_contained().to_shared(), &empty);

        // A real `CssParsingError` from the property parser. The nested error has its
        // own owned/shared pair, so compare via `Display` (semantics) plus the variant.
        let km = key_map();
        let width = CssPropertyType::from_str("width", &km).expect("width is a property");
        let inner = parse_css_property(width, "definitely-not-a-length")
            .expect_err("an invalid length must fail to parse");
        let wrapped = DynamicCssParseError::UnexpectedValue(inner);
        let round_tripped = wrapped.to_contained();
        let back = round_tripped.to_shared();
        assert!(matches!(back, DynamicCssParseError::UnexpectedValue(_)));
        assert_eq!(
            format!("{back}"),
            format!("{wrapped}"),
            "round-trip lost information from the nested CssParsingError"
        );
    }

    #[test]
    fn css_parse_error_inner_round_trips_for_every_variant() {
        let km = key_map();
        let margin =
            CombinedCssPropertyType::from_str("margin", &km).expect("margin is a shorthand");

        let cases = vec![
            CssParseErrorInner::ParseError(CssSyntaxError::UnexpectedEndOfStream(
                CssSyntaxErrorPos { row: 0, col: 0 },
            )),
            // Extreme numeric payloads must survive the FFI hop unchanged.
            CssParseErrorInner::ParseError(CssSyntaxError::InvalidAdvance(
                CssSyntaxInvalidAdvance {
                    expected: isize::MIN,
                    total: usize::MAX,
                    pos: CssSyntaxErrorPos {
                        row: usize::MAX,
                        col: usize::MAX,
                    },
                },
            )),
            CssParseErrorInner::ParseError(CssSyntaxError::UnsupportedToken(CssSyntaxErrorPos {
                row: 3,
                col: 7,
            })),
            CssParseErrorInner::UnclosedBlock,
            CssParseErrorInner::MalformedCss,
            CssParseErrorInner::DynamicCssParseError(DynamicCssParseError::InvalidBraceContents(
                "--x",
            )),
            CssParseErrorInner::PseudoSelectorParseError(
                CssPseudoSelectorParseError::EmptyNthChild,
            ),
            CssParseErrorInner::NodeTypeTag(NodeTypeTagParseError::Invalid("notatag")),
            CssParseErrorInner::UnknownPropertyKey("key", "value"),
            CssParseErrorInner::UnknownPropertyKey("", ""),
            CssParseErrorInner::VarOnShorthandProperty {
                key: margin,
                value: "var(--m)",
            },
        ];

        for case in &cases {
            assert_eq!(
                &case.to_contained().to_shared(),
                case,
                "round-trip changed the value for {case:?}"
            );
        }
    }

    #[test]
    fn css_parse_error_round_trips_including_unicode_payloads() {
        let css = "div { width: \u{1F600}; }";
        let err = CssParseError {
            css_string: css,
            error: CssParseErrorInner::UnknownPropertyKey("k\u{1F600}", "v\u{4E2D}"),
            location: loc(1, 2),
        };
        assert_eq!(err.to_contained().to_shared(), err);

        // Zero value.
        let err = CssParseError {
            css_string: "",
            error: CssParseErrorInner::MalformedCss,
            location: ErrorLocationRange::default(),
        };
        assert_eq!(err.to_contained().to_shared(), err);
    }

    #[test]
    fn css_path_parse_error_round_trips_for_every_variant() {
        let cases = vec![
            CssPathParseError::EmptyPath,
            CssPathParseError::InvalidTokenEncountered("{"),
            CssPathParseError::InvalidTokenEncountered(""),
            CssPathParseError::UnexpectedEndOfStream("div"),
            CssPathParseError::SyntaxError(CssSyntaxError::UnknownToken(CssSyntaxErrorPos {
                row: usize::MAX,
                col: 0,
            })),
            CssPathParseError::NodeTypeTag(NodeTypeTagParseError::Invalid("notatag")),
            CssPathParseError::PseudoSelectorParseError(
                CssPseudoSelectorParseError::InvalidNthChildPattern("2x"),
            ),
        ];
        for case in &cases {
            assert_eq!(
                &case.to_contained().to_shared(),
                case,
                "round-trip changed the value for {case:?}"
            );
        }
    }

    #[test]
    fn css_parse_warn_msg_round_trips_for_every_variant() {
        let inners = vec![
            CssParseWarnMsgInner::UnsupportedKeyValuePair {
                key: "foo",
                value: "bar",
            },
            CssParseWarnMsgInner::UnsupportedKeyValuePair { key: "", value: "" },
            CssParseWarnMsgInner::ParseError(CssParseErrorInner::MalformedCss),
            CssParseWarnMsgInner::SkippedRule {
                selector: None,
                error: CssParseErrorInner::UnclosedBlock,
            },
            CssParseWarnMsgInner::SkippedRule {
                selector: Some("div"),
                error: CssParseErrorInner::MalformedCss,
            },
            CssParseWarnMsgInner::SkippedDeclaration {
                key: "width",
                value: "\u{1F600}",
                error: CssParseErrorInner::MalformedCss,
            },
            CssParseWarnMsgInner::MalformedStructure {
                message: "unclosed",
            },
        ];

        for inner in &inners {
            assert_eq!(
                &inner.to_contained().to_shared(),
                inner,
                "round-trip changed the value for {inner:?}"
            );

            let msg = CssParseWarnMsg {
                warning: inner.clone(),
                location: loc(7, 42),
            };
            let back = msg.to_contained();
            let back = back.to_shared();
            assert_eq!(back, msg, "CssParseWarnMsg round-trip changed the value");
            assert_eq!(back.location, loc(7, 42), "location was not preserved");
        }
    }

    #[test]
    fn unparsed_css_rule_block_round_trips() {
        let mut declarations = BTreeMap::new();
        declarations.insert("width", ("100px", loc(1, 2)));
        declarations.insert("color", ("\u{1F600}", loc(3, 4)));

        let block = UnparsedCssRuleBlock {
            path: CssPath {
                selectors: vec![
                    CssPathSelector::Global,
                    CssPathSelector::Class("btn".to_string().into()),
                ]
                .into(),
            },
            declarations,
            // NB: deliberately no MinMaxRange condition here -- those store `f32::NAN`
            // as the "absent bound" sentinel, so they are not equal to themselves under
            // the derived `PartialEq` (see dynamic_selector.rs).
            conditions: vec![DynamicSelector::Media(MediaType::Screen)],
        };

        assert_eq!(block.to_contained().to_shared(), block);

        // Empty instance.
        let empty = UnparsedCssRuleBlock {
            path: CssPath {
                selectors: Vec::new().into(),
            },
            declarations: BTreeMap::new(),
            conditions: Vec::new(),
        };
        assert_eq!(empty.to_contained().to_shared(), empty);
    }

    // other -> new_from_str / new_from_str_inner / css_blocks_to_stylesheet

    #[test]
    fn new_from_str_valid_minimal() {
        let (css, warnings) = new_from_str("div { width: 100px; }");
        assert_eq!(css.rules.len(), 1);
        assert_eq!(css.rules.as_slice()[0].declarations.len(), 1);
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
    }

    #[test]
    fn new_from_str_empty_input_yields_an_empty_stylesheet() {
        let (css, warnings) = new_from_str("");
        assert_eq!(css.rules.len(), 0);
        assert!(warnings.is_empty());

        let (css, _warnings) = new_from_str("   \n\t  ");
        assert_eq!(css.rules.len(), 0);
    }

    #[test]
    fn new_from_str_unclosed_block_warns_instead_of_failing() {
        let (css, warnings) = new_from_str("div { width: 100px;");
        assert_eq!(css.rules.len(), 0, "an unclosed block emits no rules");
        assert!(
            warnings
                .iter()
                .any(|w| matches!(w.warning, CssParseWarnMsgInner::MalformedStructure { .. })),
            "expected a MalformedStructure warning, got {warnings:?}"
        );
    }

    #[test]
    fn new_from_str_unknown_property_is_a_warning_not_a_dropped_rule() {
        let (css, warnings) = new_from_str("div { definitely-not-a-property: 1; width: 10px; }");
        assert_eq!(css.rules.len(), 1);
        // The unknown key is skipped but the valid declaration survives.
        assert_eq!(css.rules.as_slice()[0].declarations.len(), 1);
        assert!(!warnings.is_empty(), "the unknown key should have warned");
    }

    /// Verifies that `!important` declarations parse cleanly in stylesheets and inline styles.
    #[test]
    fn an_important_declaration_keeps_its_value() {
        let (css, warnings) = new_from_str(
            "p { color: red !important; width: 10px!important; height: 5px ! IMPORTANT; \
             mso-line-height-rule: exactly; }",
        );
        assert_eq!(css.rules.len(), 1);
        let declarations = css.rules.as_slice()[0].declarations.as_slice();
        assert_eq!(
            declarations.len(),
            3,
            "colour, width and height survive, the mso- key is skipped: {declarations:?}"
        );
        let skipped: Vec<&str> = warnings
            .iter()
            .filter_map(|w| match w.warning {
                CssParseWarnMsgInner::SkippedDeclaration { key, .. } => Some(key),
                _ => None,
            })
            .collect();
        assert_eq!(
            skipped,
            vec!["mso-line-height-rule"],
            "only the unknown mso- key is skipped, no important value: {warnings:?}"
        );

        let km = key_map();
        let mut warnings = Vec::new();
        let mut inline = Vec::new();
        let r = parse_css_declaration(
            "width",
            "100% !important",
            loc(0, 0),
            &km,
            &mut warnings,
            &mut inline,
        );
        assert_eq!(r, Ok(()));
        assert_eq!(inline.len(), 1);
        // `!important` alone is no value.
        let mut none = Vec::new();
        assert!(parse_css_declaration(
            "width",
            "!important",
            loc(0, 0),
            &km,
            &mut Vec::new(),
            &mut none
        )
        .is_err());
    }

    /// Keeps `--boxw` custom-property definitions and unresolved `var()` references intact for
    /// cascade resolution (verified end-to-end in `core/tests/custom_properties.rs`).
    #[test]
    fn a_custom_property_definition_is_kept_and_its_reference_stays_dynamic() {
        let (css, warnings) = new_from_str(":root{--boxw:150px} .v{width:var(--boxw)}");
        let rules = css.rules.as_slice();
        assert_eq!(rules.len(), 2, "{rules:?}");
        assert_eq!(
            rules[0].declarations.as_slice(),
            &[CssDeclaration::CustomProperty(crate::css::CssCustomProperty {
                name: "boxw".into(),
                value: "150px".into(),
            })][..]
        );
        assert_eq!(
            rules[1].declarations.as_slice(),
            &[CssDeclaration::Dynamic(DynamicCssProperty {
                dynamic_id: "boxw".into(),
                default_value: CssProperty::initial(CssPropertyType::Width),
            })][..]
        );
        assert!(
            warnings
                .iter()
                .any(|w| matches!(w.warning, CssParseWarnMsgInner::VarWithoutFallback { .. })),
            "a var() without a fallback warns: {warnings:?}"
        );
    }

    #[test]
    fn a_var_reference_keeps_its_fallback_for_the_cascade() {
        let (css, warnings) = new_from_str(".v{width:var(--nope, 42px)}");
        assert!(warnings.is_empty(), "{warnings:?}");
        let d = &css.rules.as_slice()[0].declarations.as_slice()[0];
        let CssDeclaration::Dynamic(dy) = d else {
            panic!("the reference must stay Dynamic, got {d:?}");
        };
        assert_eq!(dy.dynamic_id.as_str(), "nope");
        // No environment: the fallback.
        let (direct, _) = new_from_str(".v{width:42px}");
        let CssDeclaration::Static(p) = &direct.rules.as_slice()[0].declarations.as_slice()[0]
        else {
            panic!("static");
        };
        assert_eq!(d.resolve_in_cascade(None), Some(p.clone()));
    }

    #[test]
    fn custom_property_definitions_keep_their_conditions() {
        let (css, warnings) = new_from_str(
            "@theme(dark) { :root { --bg: #272822; } } @theme(light) { :root { --bg: #fafafa; } }",
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let rules = css.rules.as_slice();
        assert_eq!(rules.len(), 2, "{rules:?}");
        for (rule, (theme, value)) in rules.iter().zip([
            (crate::dynamic_selector::ModeCondition::Dark, "#272822"),
            (crate::dynamic_selector::ModeCondition::Light, "#fafafa"),
        ]) {
            assert_eq!(
                rule.conditions.as_slice(),
                &[DynamicSelector::Mode(theme)][..],
                "both definitions survive, each under its own condition"
            );
            assert_eq!(
                rule.declarations.as_slice(),
                &[CssDeclaration::CustomProperty(crate::css::CssCustomProperty {
                    name: "bg".into(),
                    value: value.into(),
                })][..]
            );
        }
    }

    #[test]
    fn a_custom_property_value_is_kept_verbatim() {
        let (css, _) = new_from_str(".a { --shadow:  0 0 4px var(--c, #000) ; }");
        let decls = css.rules.as_slice()[0].declarations.as_slice();
        assert!(
            decls.contains(&CssDeclaration::CustomProperty(crate::css::CssCustomProperty {
                name: "shadow".into(),
                value: "0 0 4px var(--c, #000)".into(),
            })),
            "{decls:?}"
        );
    }

    /// Verifies that an empty custom property (`--empty: ;`) parses without dropping subsequent rules.
    #[test]
    fn an_empty_declaration_value_does_not_lose_the_stylesheet() {
        let (css, warnings) = new_from_str(".a { --empty: ; } .b { color: red; }");
        assert_eq!(css.rules.as_slice().len(), 2, "{warnings:?}");
    }

    #[test]
    fn a_var_without_a_fallback_warns_once_per_declaration() {
        let (_, warnings) = new_from_str(".a { color: var(--fg); width: var(--w, 1px); }");
        let n = warnings
            .iter()
            .filter(|w| matches!(w.warning, CssParseWarnMsgInner::VarWithoutFallback { .. }))
            .count();
        assert_eq!(n, 1, "{warnings:?}");
    }

    /// `new_from_str` documents "Never panics" -- hold it to that.
    #[test]
    fn new_from_str_hostile_input_never_panics() {
        let long_rule = "div { width: 100px; }".repeat(2_000);
        let deep_nesting = format!("{}{}", "div {".repeat(500), "}".repeat(500));
        let unbalanced_open = "{".repeat(5_000);
        let unbalanced_close = "}".repeat(5_000);
        let long_selector = format!("{} {{ width: 1px; }}", "div ".repeat(10_000));

        let mut inputs: Vec<&str> = HOSTILE.to_vec();
        inputs.push(&long_rule);
        inputs.push(&deep_nesting);
        inputs.push(&unbalanced_open);
        inputs.push(&unbalanced_close);
        inputs.push(&long_selector);
        inputs.push("div { width: \u{1F600}; }");
        inputs.push("\u{1F600} { \u{4E2D}: \u{6587}; }");
        inputs.push("div { width: 100px; /* unterminated");
        inputs.push("@media (min-width: 800px) { div { width: 1px; } }");
        inputs.push("@theme(dark) { div { width: 1px; } }");
        inputs.push("@lang(\"de-DE\") { div { width: 1px; } }");
        inputs.push("@container sidebar (min-width: 400px) { div { width: 1px; } }");
        inputs.push("@definitely-not-an-at-rule x { div { width: 1px; } }");
        inputs.push(".a { .b { :hover { width: 1px; } } }");
        inputs.push("div[data-x=\"y\"] { width: 1px; }");
        inputs.push("div[ { width: 1px; }");
        inputs.push("a, b, , c { width: 1px; }");
        inputs.push("div:nth-child(999999999999) { width: 1px; }");

        for input in inputs {
            let r = catch(|| {
                let (css, warnings) = new_from_str(input);
                (css.rules.len(), warnings.len())
            });
            assert!(
                r.is_ok(),
                "new_from_str({:.60?}) panicked despite the `Never panics` contract: {}",
                input,
                r.unwrap_err()
            );
        }
    }

    #[test]
    fn a_footnote_rule_in_a_page_rule_is_kept_under_the_footnote_area_path() {
        let (css, warnings) = new_from_str(
            "p { width: 1px; } \
             @page { margin: 2cm; @footnote { border-top: 1px solid red; padding-top: 4px; \
             max-height: 100px; } @top-center { content: \"x\"; } } \
             div { height: 2px; }",
        );
        // Only the unsupported margin box produces a warning.
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            matches!(
                &warnings[0].warning,
                CssParseWarnMsgInner::MalformedStructure { message } if message.contains("margin boxes")
            ),
            "{warnings:?}"
        );
        // The two ordinary rules, and the footnote area's.
        assert_eq!(css.rules.len(), 3);
        let area: Vec<_> = css.footnote_area_declarations().collect();
        let has = |ty: CssPropertyType| {
            area.iter().any(|d| matches!(d, CssDeclaration::Static(p) if p.get_type() == ty))
        };
        assert!(
            has(CssPropertyType::BorderTopWidth)
                && has(CssPropertyType::BorderTopStyle)
                && has(CssPropertyType::BorderTopColor)
                && has(CssPropertyType::PaddingTop)
                && has(CssPropertyType::MaxHeight),
            "{area:?}"
        );
        // Non-`@footnote` descriptors inside `@page` are not emitted as declarations.
        assert!(!has(CssPropertyType::MarginTop) && !has(CssPropertyType::Content));
        assert_eq!(
            css.rules.as_slice()[2].path.selectors.as_ref().len(),
            1,
            "the rule after the @page rule is parsed as before"
        );
    }

    #[test]
    fn a_page_rule_without_a_footnote_rule_adds_nothing() {
        // As before `@page` was parsed at all: the rules around it stand, an
        // unknown at-rule next to it is skipped.
        let with = new_from_str(
            "p { width: 1px; } @page { margin: 2cm; size: A4; } \
             @unknown-rule foo { x { y: z; } } div { height: 2px; }",
        )
        .0;
        let without = new_from_str("p { width: 1px; } div { height: 2px; }").0;
        assert_eq!(with.rules.len(), 2);
        assert_eq!(with.rules.as_slice()[0], without.rules.as_slice()[0]);
        assert_eq!(with.rules.as_slice()[1], without.rules.as_slice()[1]);
        assert_eq!(with.footnote_area_declarations().count(), 0);
    }

    #[test]
    fn a_page_rule_with_a_page_selector_is_skipped_with_a_warning() {
        // A named page. (`@page :first` does not get this far: the
        // tokenizer stops at a `:` in an at-rule's prelude, as it did
        // before `@page` was parsed.)
        let (css, warnings) = new_from_str(
            "@page chapter { @footnote { border-top: 1px solid red; } } div { height: 2px; }",
        );
        assert_eq!(css.footnote_area_declarations().count(), 0);
        assert_eq!(css.rules.len(), 1, "the rule after it is parsed: {warnings:?}");
        assert!(!warnings.is_empty());
    }

    #[test]
    fn new_from_str_at_rules_attach_conditions_to_nested_rules() {
        let (css, _warnings) = new_from_str("@media screen { div { width: 1px; } }");
        assert_eq!(css.rules.len(), 1);
        let rule = &css.rules.as_slice()[0];
        assert!(
            rule.conditions
                .as_slice()
                .contains(&DynamicSelector::Media(MediaType::Screen)),
            "the @media condition was not attached: {:?}",
            rule.conditions.as_slice()
        );
    }

    /// Verifies that a nested `@media` block inside an inline style keeps declarations in source
    /// order under the same selector.
    #[test]
    fn an_at_rule_nested_in_a_rule_sits_between_the_declarations_around_it() {
        let css = crate::css::Css::parse_inline(
            "color: red; @media (prefers-color-scheme: dark) { color: blue; } width: 5px;",
        );
        let describe = |r: &crate::css::CssRuleBlock| {
            (
                r.conditions.as_slice().to_vec(),
                r.declarations
                    .as_slice()
                    .iter()
                    .map(|d| alloc::format!("{d:?}"))
                    .collect::<Vec<_>>(),
            )
        };
        let rules: Vec<_> = css.rules.as_slice().iter().map(describe).collect();

        // Preserves source order (`color: red`, dark block, `width: 5px`) for cascade priority.
        let dark = |c: &Vec<DynamicSelector>| {
            c.contains(&DynamicSelector::Mode(crate::dynamic_selector::ModeCondition::Dark))
        };
        assert_eq!(rules.len(), 3, "before, block, after: got {rules:#?}");
        assert!(
            rules[0].0.is_empty() && rules[0].1.len() == 1 && rules[0].1[0].contains("#ff0000"),
            "first the plain `color: red`, got {rules:#?}"
        );
        assert!(
            dark(&rules[1].0) && rules[1].1.len() == 1,
            "then the dark block's own `color: blue`, got {rules:#?}"
        );
        assert!(
            rules[2].0.is_empty() && rules[2].1.len() == 1,
            "then the plain `width: 5px` that followed the block, got {rules:#?}"
        );
    }

    #[test]
    fn new_from_str_comma_separated_selectors_emit_one_rule_each() {
        let (css, _warnings) = new_from_str("div, p { width: 1px; }");
        assert_eq!(
            css.rules.len(),
            2,
            "each selector in the list gets its own rule"
        );
    }

    #[test]
    fn new_from_str_inner_matches_new_from_str() {
        let css_string = "div { width: 100px; }";
        let mut tokenizer = Tokenizer::new(css_string);
        let mut kf = Vec::new();
        let (rules, warnings) = new_from_str_inner(
            css_string,
            &mut tokenizer,
            &mut kf,
            &mut RuleRoom::of(css_string.len(), &ContentLimits::standard()),
        );
        assert_eq!(rules.len(), 1);
        assert!(warnings.is_empty());
    }

    #[test]
    fn get_error_location_tracks_the_tokenizer_position() {
        let css_string = "div { width: 100px; }";
        let mut tokenizer = Tokenizer::new(css_string);
        assert_eq!(get_error_location(&tokenizer).original_pos, 0);

        let _ = tokenizer.parse_next();
        let after = get_error_location(&tokenizer).original_pos;
        assert!(after > 0, "the tokenizer position did not advance");
        assert!(
            after <= css_string.len(),
            "the tokenizer position ran past the end of the input"
        );

        // Position on an empty document is 0 and must not panic.
        let empty = Tokenizer::new("");
        assert_eq!(get_error_location(&empty).original_pos, 0);
    }

    #[test]
    fn css_blocks_to_stylesheet_parses_known_keys_and_warns_on_unknown_ones() {
        let css_string = "div { width: 100px; }";

        let mut declarations = BTreeMap::new();
        declarations.insert("width", ("100px", loc(6, 18)));
        let good = UnparsedCssRuleBlock {
            path: CssPath {
                selectors: vec![CssPathSelector::Global].into(),
            },
            declarations,
            conditions: Vec::new(),
        };

        let mut declarations = BTreeMap::new();
        declarations.insert("definitely-not-a-property", ("1", loc(0, 1)));
        let bad = UnparsedCssRuleBlock {
            path: CssPath {
                selectors: vec![CssPathSelector::Global].into(),
            },
            declarations,
            conditions: Vec::new(),
        };

        let (rules, warnings) = css_blocks_to_stylesheet(vec![good, bad], css_string);
        assert_eq!(rules.len(), 2, "both blocks are emitted");
        assert_eq!(rules[0].declarations.len(), 1);
        assert_eq!(rules[1].declarations.len(), 0, "the unknown key is dropped");
        assert_eq!(
            warnings.len(),
            1,
            "the unknown key produced exactly one warning"
        );
        assert!(matches!(
            warnings[0].warning,
            CssParseWarnMsgInner::SkippedDeclaration { .. }
        ));
    }

    #[test]
    fn css_blocks_to_stylesheet_empty_input_is_empty_output() {
        let (rules, warnings) = css_blocks_to_stylesheet(Vec::new(), "");
        assert!(rules.is_empty());
        assert!(warnings.is_empty());
    }
}

#[cfg(test)]
mod keyframes_tests {
    use super::*;

    /// Verifies that `@keyframes` nested inside `@media` parses while preserving surrounding rules
    /// (enclosing conditions do not gate keyframes yet).
    #[test]
    fn keyframes_inside_media_parse_and_rules_survive() {
        let css = r#"
            p { color: red; }
            @media (min-width: 100px) {
                @keyframes nested { from { opacity: 0; } 50% { opacity: 0.5; } to { opacity: 1; } }
                div { color: blue; }
            }
            span { color: green; }
        "#;
        let (parsed, _warnings) = new_from_str(css);
        let kf: Vec<_> = parsed.keyframes.as_ref().iter().collect();
        assert_eq!(
            kf.len(),
            1,
            "nested @keyframes must parse: {:?}",
            parsed.keyframes
        );
        assert_eq!(kf[0].name.as_str(), "nested");
        let permilles: Vec<u16> = kf[0].stops.iter().map(|s| s.permille).collect();
        assert_eq!(permilles, vec![0, 500, 1000]);
        // All three rules survive with their declarations.
        let total_rules: usize = parsed.rules.as_ref().len();
        assert_eq!(total_rules, 3, "p + div + span: {:#?}", parsed.rules);
    }

    /// Verifies that `@keyframes` inside a CSS comment is ignored.
    #[test]
    fn keyframes_inside_comment_do_not_register() {
        let css = r#"
            /* @keyframes ghost { from { opacity: 0; } to { opacity: 1; } } */
            p { color: red; }
        "#;
        let (parsed, _warnings) = new_from_str(css);
        assert_eq!(
            parsed.keyframes.as_ref().len(),
            0,
            "commented-out @keyframes registered: {:?}",
            parsed.keyframes
        );
        assert_eq!(parsed.rules.as_ref().len(), 1);
    }

    /// Fractional percent stops (`62.5%`) keep parsing through the native
    /// path (tokenized as one TypeSelector since azul-simplecss 0.2.1), and
    /// a comma list shares its declaration set across stops.
    #[test]
    fn keyframes_fractional_and_comma_list_stops() {
        let css = "@keyframes k { 62.5%, to { opacity: 1; } }";
        let (parsed, _warnings) = new_from_str(css);
        let kf: Vec<_> = parsed.keyframes.as_ref().iter().collect();
        assert_eq!(kf.len(), 1);
        let permilles: Vec<u16> = kf[0].stops.iter().map(|s| s.permille).collect();
        assert_eq!(permilles, vec![625, 1000]);
        assert_eq!(kf[0].stops.as_ref()[0].props.as_ref().len(), 1);
        assert_eq!(kf[0].stops.as_ref()[1].props.as_ref().len(), 1);
    }

    /// Verifies that parsing `@keyframes` leaves surrounding rules intact.
    #[test]
    fn keyframes_parse_and_do_not_disturb_rules() {
        let css = r#"
            div { width: 50px; }
            @keyframes flyOutRight {
                from { transform: translateX(0px); opacity: 1; }
                50% { opacity: 0.75; }
                to { transform: translateX(200px); width: 0px; }
            }
            p { height: 10px; }
        "#;
        let (parsed, warnings) = new_from_str(css);
        assert!(
            warnings.is_empty(),
            "keyframes must not produce rule-parser warnings: {warnings:#?}"
        );
        assert_eq!(parsed.keyframes.as_ref().len(), 1);
        let kf = &parsed.keyframes.as_ref()[0];
        assert_eq!(kf.name.as_str(), "flyOutRight");
        let stops = kf.stops.as_ref();
        assert_eq!(stops.len(), 3);
        assert_eq!(stops[0].permille, 0);
        assert_eq!(stops[1].permille, 500);
        assert_eq!(stops[2].permille, 1000);
        assert_eq!(
            stops[0].props.as_ref().len(),
            2,
            "from: transform + opacity"
        );
        assert_eq!(stops[2].props.as_ref().len(), 2, "to: transform + width");

        // Surrounding rules remain intact rather than being half-tokenized into junk selectors.
        let (no_kf, _) = new_from_str("div { width: 50px; } p { height: 10px; }");
        assert_eq!(parsed.rules.as_ref().len(), no_kf.rules.as_ref().len());
    }

    /// The three animation properties parse through the ordinary declaration
    /// path with name/duration/timing, and `-azul-`-prefixed names resolve.
    #[test]
    fn animation_properties_parse() {
        let css = r#"
            #sidebar {
                -azul-animation-out: flyOutRight 1s;
                -azul-animation-in: flyInLeft 500ms spring;
                animation: all 2s ease-out;
            }
        "#;
        let (parsed, warnings) = new_from_str(css);
        assert!(warnings.is_empty(), "{warnings:#?}");
        let rules = parsed.rules.as_ref();
        assert_eq!(rules.len(), 1);
        let decls = rules[0].declarations.as_ref();
        assert_eq!(decls.len(), 3, "{decls:#?}");
        let mut found_out = false;
        let mut found_all = false;
        for d in decls {
            let crate::css::CssDeclaration::Static(prop) = d else {
                continue;
            };
            if let crate::props::property::CssProperty::AnimationOut(v) = prop {
                let list = v.get_property().cloned().unwrap_or_default();
                let a = &list.as_ref()[0];
                assert_eq!(a.name.as_str(), "flyOutRight");
                assert_eq!(
                    a.duration,
                    crate::props::basic::time::CssDuration::from_millis(1000)
                );
                found_out = true;
            }
            if let crate::props::property::CssProperty::Animation(v) = prop {
                let list = v.get_property().cloned().unwrap_or_default();
                let a = &list.as_ref()[0];
                assert_eq!(a.name.as_str(), "all");
                assert_eq!(
                    a.duration,
                    crate::props::basic::time::CssDuration::from_millis(2000)
                );
                assert_eq!(
                    a.timing,
                    crate::props::basic::animation::AnimationTiming::EaseOut
                );
                found_all = true;
            }
        }
        assert!(found_out && found_all);
    }
}

/// Tests for CSS `env()` safe-area inset and `system:` length parsing.
#[cfg(test)]
mod env_tests {
    use super::*;
    use crate::{
        css::CssDeclaration,
        dynamic_selector::{DynamicSelectorContext, EnvVariable},
        props::property::{parse_css_property, CssPropertyType},
    };

    fn only_declaration(css: &str) -> CssDeclaration {
        let (parsed, warnings) = new_from_str(css);
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
        let rules: Vec<_> = parsed.rules().collect();
        assert_eq!(rules.len(), 1, "one rule expected");
        let decls = rules[0].declarations.as_ref();
        assert_eq!(decls.len(), 1, "one declaration expected, got {decls:?}");
        decls[0].clone()
    }

    #[test]
    fn env_with_fallback_parses_to_a_dynamic_env_declaration() {
        let d = only_declaration("div { padding-bottom: env(safe-area-inset-bottom, 7px); }");
        assert_eq!(d.env_variable(), Some(EnvVariable::SafeAreaInsetBottom));
        assert_eq!(d.get_type(), Some(CssPropertyType::PaddingBottom));
        assert!(d.is_cascade_resolvable());
        assert!(d.depends_on_dynamic_context());
        // Without a context the fallback is the value.
        let seven = parse_css_property(CssPropertyType::PaddingBottom, "7px").unwrap();
        assert_eq!(d.resolve_in_cascade(None), Some(seven));
    }

    #[test]
    fn env_without_fallback_defaults_to_zero() {
        let d = only_declaration("div { margin-top: env(safe-area-inset-top); }");
        assert_eq!(d.env_variable(), Some(EnvVariable::SafeAreaInsetTop));
        let zero = parse_css_property(CssPropertyType::MarginTop, "0px").unwrap();
        assert_eq!(d.resolve_in_cascade(None), Some(zero));
    }

    #[test]
    fn every_defined_name_round_trips_through_the_parser() {
        for v in EnvVariable::ALL {
            let css = format!("div {{ top: env({}, 1px); }}", v.as_css_name());
            let d = only_declaration(&css);
            assert_eq!(d.env_variable(), Some(v), "{css}");
            assert_eq!(
                EnvVariable::from_dynamic_id(v.dynamic_id().as_str()),
                Some(v)
            );
        }
        assert_eq!(EnvVariable::from_dynamic_id("my-var"), None);
    }

    #[test]
    fn unknown_env_name_with_a_fallback_is_the_fallback_statically() {
        let d = only_declaration("div { padding-bottom: env(no-such-thing, 7px); }");
        assert_eq!(d.env_variable(), None);
        let seven = parse_css_property(CssPropertyType::PaddingBottom, "7px").unwrap();
        assert_eq!(d, CssDeclaration::Static(seven));
    }

    #[test]
    fn unknown_env_name_without_a_fallback_is_dropped_with_a_warning() {
        let (parsed, warnings) = new_from_str("div { padding-bottom: env(no-such-thing); }");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        let rules: Vec<_> = parsed.rules().collect();
        assert!(
            rules.iter().all(|r| r.declarations.as_ref().is_empty()),
            "the declaration must not survive: {rules:?}"
        );
    }

    #[test]
    fn env_on_a_shorthand_expands_to_the_longhands() {
        let (parsed, warnings) = new_from_str("div { padding: env(safe-area-inset-top, 4px); }");
        assert!(warnings.is_empty(), "{warnings:?}");
        let rules: Vec<_> = parsed.rules().collect();
        let decls = rules[0].declarations.as_ref();
        assert_eq!(decls.len(), 4, "{decls:?}");
        for d in decls {
            assert_eq!(d.env_variable(), Some(EnvVariable::SafeAreaInsetTop));
        }
        let types: Vec<_> = decls.iter().filter_map(CssDeclaration::get_type).collect();
        assert!(types.contains(&CssPropertyType::PaddingLeft));
        assert!(types.contains(&CssPropertyType::PaddingBottom));
    }

    #[test]
    fn env_is_not_mistaken_for_var_and_var_is_not_mistaken_for_env() {
        // Both stay Dynamic (both are resolved by the cascade); the env()
        // keeps its prefix, the var() does not get one.
        let (parsed, warnings) = new_from_str(
            ":root { --gap: 3px; } div { margin-left: var(--gap, 1px); padding-bottom: \
             env(safe-area-inset-bottom, 7px); }",
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let div = parsed
            .rules()
            .find(|r| r.declarations.as_ref().len() == 2)
            .expect("the div rule");
        let decls = div.declarations.as_ref();
        assert_eq!(decls[0].env_variable(), None);
        assert!(
            matches!(&decls[0], CssDeclaration::Dynamic(d) if d.dynamic_id.as_str() == "gap"),
            "{decls:?}"
        );
        assert_eq!(
            decls[1].env_variable(),
            Some(EnvVariable::SafeAreaInsetBottom)
        );
        assert!(div.depends_on_dynamic_context());
    }

    #[test]
    fn resolve_in_cascade_reads_the_live_inset_and_keeps_the_declared_type() {
        let d = only_declaration("div { padding-bottom: env(safe-area-inset-bottom, 7px); }");
        let mut ctx = DynamicSelectorContext {
            safe_area_bottom: 34.0,
            ..Default::default()
        };
        let live = parse_css_property(CssPropertyType::PaddingBottom, "34px").unwrap();
        assert_eq!(d.resolve_in_cascade(Some(&ctx)), Some(live));

        // NaN = the platform reported no inset for that edge: the fallback.
        ctx.safe_area_bottom = f32::NAN;
        let seven = parse_css_property(CssPropertyType::PaddingBottom, "7px").unwrap();
        assert_eq!(d.resolve_in_cascade(Some(&ctx)), Some(seven));

        // Value takes the property's type rather than the fallback's unit.
        let w = only_declaration("div { width: env(safe-area-inset-left, 1em); }");
        ctx.safe_area_left = 20.5;
        let live_w = parse_css_property(CssPropertyType::Width, "20.5px").unwrap();
        assert_eq!(w.resolve_in_cascade(Some(&ctx)), Some(live_w));
    }

    #[test]
    fn env_titlebar_area_x_with_a_fallback_parses_on_margin_left() {
        let d = only_declaration("div { margin-left: env(titlebar-area-x, 12px); }");
        assert_eq!(
            d.env_variable().map(|v| v.as_css_name()),
            Some("titlebar-area-x")
        );
        assert!(d.depends_on_dynamic_context());
        let twelve = parse_css_property(CssPropertyType::MarginLeft, "12px").unwrap();
        assert_eq!(d.resolve_in_cascade(None), Some(twelve));
    }

    #[test]
    fn env_titlebar_area_height_without_a_fallback_is_zero_until_a_window_has_an_area() {
        let d = only_declaration("div { padding-top: env(titlebar-area-height); }");
        assert_eq!(
            d.env_variable().map(|v| v.as_css_name()),
            Some("titlebar-area-height")
        );
        let zero = parse_css_property(CssPropertyType::PaddingTop, "0px").unwrap();
        assert_eq!(d.resolve_in_cascade(None), Some(zero.clone()));
        assert_eq!(
            d.resolve_in_cascade(Some(&DynamicSelectorContext::default())),
            Some(zero),
            "a context without a title bar area"
        );
    }

    #[test]
    fn a_system_titlebar_length_parses_on_margin_left_as_an_environment_value() {
        let d = only_declaration("div { margin-left: system:titlebar-button-width; }");
        assert_eq!(
            d.env_variable().map(|v| v.as_css_name()),
            Some("system:titlebar-button-width")
        );
        assert!(d.depends_on_dynamic_context());
        let zero = parse_css_property(CssPropertyType::MarginLeft, "0px").unwrap();
        assert_eq!(d.resolve_in_cascade(None), Some(zero));
    }

    #[test]
    fn env_inside_calc_keeps_the_value_and_takes_the_fallback_without_a_window() {
        let d = only_declaration("div { width: calc(100% - env(titlebar-area-x, 0px)); }");
        assert_eq!(d.get_type(), Some(CssPropertyType::Width));
        assert!(d.depends_on_dynamic_context());
        let fallback = parse_css_property(CssPropertyType::Width, "calc(100% - 0px)").unwrap();
        assert_eq!(d.resolve_in_cascade(None), Some(fallback));
    }

    const AREA: crate::system::TitlebarArea = crate::system::TitlebarArea {
        x: 86.0,
        y: 0.0,
        width: 714.0,
        height: 28.0,
    };

    #[test]
    fn env_inside_calc_takes_the_live_length_and_prints_as_written() {
        let d = only_declaration("div { width: calc(100% - env(titlebar-area-x, 0px)); }");
        let ctx = DynamicSelectorContext::default().with_titlebar_area(Some(AREA));
        let live = parse_css_property(CssPropertyType::Width, "calc(100% - 86px)").unwrap();
        assert_eq!(d.resolve_in_cascade(Some(&ctx)), Some(live));
        assert_eq!(d.format_css(), "width: calc(100% - env(titlebar-area-x, 0px));");
    }

    #[test]
    fn env_inside_calc_with_an_unknown_name_and_no_fallback_is_dropped_with_a_warning() {
        let (parsed, warnings) = new_from_str("div { width: calc(100% - env(no-such-thing)); }");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            parsed.rules().all(|r| r.declarations.as_ref().is_empty()),
            "the declaration must not survive"
        );
    }

    #[test]
    fn system_titlebar_height_is_the_title_bar_areas_height_and_prints_as_written() {
        let system = only_declaration("div { padding-top: system:titlebar-height; }");
        let env = only_declaration("div { padding-top: env(titlebar-area-height); }");
        let ctx = DynamicSelectorContext::default().with_titlebar_area(Some(AREA));
        let live = parse_css_property(CssPropertyType::PaddingTop, "28px").unwrap();
        assert_eq!(system.resolve_in_cascade(Some(&ctx)), Some(live.clone()));
        assert_eq!(env.resolve_in_cascade(Some(&ctx)), Some(live));
        assert_eq!(system.format_css(), "padding-top: system:titlebar-height;");
    }

    #[test]
    fn a_system_length_among_a_shorthands_components_feeds_its_own_sides() {
        let (parsed, warnings) = new_from_str("div { padding: system:titlebar-height 8px; }");
        assert!(warnings.is_empty(), "{warnings:?}");
        let rules: Vec<_> = parsed.rules().collect();
        let decls = rules[0].declarations.as_ref();
        assert_eq!(decls.len(), 4, "{decls:?}");
        let height = Some(EnvVariable::System(
            crate::props::basic::pixel::SystemMetricRef::TitlebarHeight,
        ));
        for d in decls {
            let reads = matches!(
                d.get_type(),
                Some(CssPropertyType::PaddingTop | CssPropertyType::PaddingBottom)
            );
            assert_eq!(d.env_variable() == height, reads, "{d:?}");
        }
    }

    #[test]
    fn plain_values_and_calc_wrapped_env_are_untouched_by_the_env_check() {
        assert!(check_if_value_is_css_env("100px").is_none());
        assert!(check_if_value_is_css_env("var(--x, 1px)").is_none());
        // Non-standalone `env()` inside `calc()` falls through to the regular value parser.
        assert!(check_if_value_is_css_env("calc(20px + env(safe-area-inset-bottom))").is_none());
    }
}

/// Tests that invalid selectors invalidate the entire rule (Selectors 4 section 3.7) instead of
/// matching partially.
#[cfg(test)]
mod invalid_selector_tests {
    use super::*;
    use crate::css::CssRuleBlock;

    fn parse(css: &str) -> (Vec<CssRuleBlock>, usize) {
        let mut tokenizer = Tokenizer::new(css);
        let mut keyframes = Vec::new();
        let (rules, warnings) = new_from_str_inner(
            css,
            &mut tokenizer,
            &mut keyframes,
            &mut RuleRoom::of(css.len(), &ContentLimits::standard()),
        );
        (rules, warnings.len())
    }

    fn paths(rules: &[CssRuleBlock]) -> Vec<String> {
        rules.iter().map(|r| r.path.to_string()).collect()
    }

    #[test]
    fn unknown_pseudo_element_drops_the_rule() {
        let (rules, warnings) =
            parse(".word { color: transparent; } .word::definitelynotapseudo { color: #000; }");
        assert_eq!(paths(&rules), [".word"]);
        assert_eq!(rules[0].declarations.len(), 1);
        assert_eq!(warnings, 1);
    }

    /// `::selection` is a rule of its host for the look of selected text: it never touches the host's own.
    #[test]
    fn a_selection_rule_sets_the_look_of_selected_text() {
        let (rules, warnings) =
            parse("::selection { background-color: #b3d4fc; color: #000; } a, p:hover::selection { color: red; }");
        assert_eq!(paths(&rules), ["*", "a", "p:hover"]);
        assert_eq!(warnings, 0);
        let set = |rule: &CssRuleBlock| -> Vec<CssPropertyType> {
            let mut types: Vec<_> = rule
                .declarations
                .as_ref()
                .iter()
                .filter_map(|declaration| match declaration {
                    CssDeclaration::Static(property) => Some(property.get_type()),
                    _ => None,
                })
                .collect();
            types.sort();
            types
        };
        let mut both = [CssPropertyType::SelectionBackgroundColor, CssPropertyType::SelectionColor];
        both.sort();
        assert_eq!(set(&rules[0]), both);
        assert_eq!(set(&rules[1]), [CssPropertyType::TextColor]);
        assert_eq!(set(&rules[2]), [CssPropertyType::SelectionColor]);
    }

    /// What selected text cannot have is said, not put on the host.
    #[test]
    fn a_selection_rule_leaves_out_what_selected_text_cannot_have() {
        let (rules, warnings) = parse("p::selection { width: 1px; color: red; }");
        assert_eq!(paths(&rules), ["p"]);
        assert_eq!(rules[0].declarations.len(), 1);
        assert_eq!(warnings, 1);
    }

    #[test]
    fn unknown_pseudo_class_drops_the_rule() {
        let (rules, _) = parse("p:definitelynotapseudo { width: 1px; } div { width: 2px; }");
        assert_eq!(paths(&rules), ["div"]);
    }

    #[test]
    fn selector_that_is_only_an_unknown_pseudo_drops_the_rule() {
        // No parseable part at all: the block must still be consumed as a (dropped)
        // rule, not have its declarations leak into the next one.
        let (rules, _) = parse("::definitelynotapseudo { color: #000; } div { width: 2px; }");
        assert_eq!(paths(&rules), ["div"]);
        assert_eq!(rules[0].declarations.len(), 1);
    }

    #[test]
    fn one_invalid_selector_invalidates_the_whole_list() {
        let (rules, _) = parse(".a, .b::definitelynotapseudo { width: 1px; } .c { width: 2px; }");
        assert_eq!(paths(&rules), [".c"]);
    }

    #[test]
    fn unknown_type_selector_drops_the_rule() {
        let (rules, _) = parse("div definitelynotatag { width: 1px; } span { width: 2px; }");
        assert_eq!(paths(&rules), ["span"]);
    }

    #[test]
    fn malformed_attribute_selector_drops_the_rule() {
        let (rules, _) = parse("div[ { width: 1px; } span { width: 2px; }");
        assert!(
            !paths(&rules).contains(&"div".to_string()),
            "{:?}",
            paths(&rules)
        );
    }

    #[test]
    fn rules_nested_in_an_invalid_rule_are_dropped() {
        let (rules, _) =
            parse(".x::definitelynotapseudo { .y { width: 1px; } width: 3px; } .z { width: 2px; }");
        assert_eq!(paths(&rules), [".z"]);
    }

    #[test]
    fn valid_rules_around_an_invalid_one_are_unaffected() {
        let (rules, warnings) = parse(".a { width: 1px; } .b:hover { width: 2px; } .c::nope { width: 3px; } .d .e { width: 4px; }");
        assert_eq!(paths(&rules), [".a", ".b:hover", ".d .e"]);
        assert_eq!(warnings, 1);
    }

    #[test]
    fn first_child_and_last_child_are_the_standard_names_of_first_and_last() {
        // `:first-child` and `:last-child` (CSS Selectors 3) map to `First` / `Last` alongside
        // `:first` / `:last`.
        let (rules, warnings) = parse("td:first-child { width: 1px; } li:last-child { width: 2px; }");
        assert_eq!(warnings, 0, "both pseudo-classes parse");
        assert_eq!(paths(&rules), ["td:first", "li:last"]);
        assert_eq!(
            pseudo_selector_from_str("first-child", None),
            Ok(CssPathPseudoSelector::First)
        );
        assert_eq!(
            pseudo_selector_from_str("last-child", None),
            Ok(CssPathPseudoSelector::Last)
        );
    }

    #[test]
    fn a_generated_pseudo_element_is_a_child_of_its_host() {
        use crate::css::CssPathSelector::{Class, DirectChildren, Global, PseudoSelector, Type};
        let (rules, warnings) = parse(
            "div::before { content: \"a\"; } p:after { content: \"b\"; } \
             ::after { content: \"c\"; } .go:hover::after { content: \"d\"; }",
        );
        assert_eq!(warnings, 0, "both spellings parse");
        assert_eq!(
            rules[0].path.selectors.as_ref(),
            &[Type(NodeTypeTag::Div), DirectChildren, Type(NodeTypeTag::Before)]
        );
        assert_eq!(
            rules[2].path.selectors.as_ref(),
            &[Global, DirectChildren, Type(NodeTypeTag::After)],
            "a bare pseudo-element has any element for its host"
        );
        assert_eq!(
            rules[3].path.selectors.as_ref(),
            &[
                Class("go".into()),
                DirectChildren,
                Type(NodeTypeTag::After),
                PseudoSelector(CssPathPseudoSelector::Hover),
            ],
            "the host's state moves onto the pseudo-element, which shares it"
        );
        assert_eq!(
            paths(&rules),
            ["div::before", "p::after", "*::after", ".go::after:hover"]
        );
        assert_eq!(
            parse_css_path(".go::after:hover").map(|p| p.selectors.as_ref().to_vec()),
            Ok(rules[3].path.selectors.as_ref().to_vec()),
            "the printed path parses back to the same path"
        );

        // Nested, a bare pseudo-element is the parent rule's own.
        let (nested, _) = parse(".card { ::after { content: \"x\"; } }");
        assert_eq!(paths(&nested), [".card::after"]);
    }
}

#[cfg(test)]
mod key_map_work_tests {
    use crate::{css::Css, props::property::KEY_MAP_BUILDS};

    fn builds() -> usize {
        KEY_MAP_BUILDS.with(core::cell::Cell::get)
    }

    #[test]
    fn parsing_inline_styles_does_not_build_the_property_name_maps_again() {
        // A virtualized list builds its rows with inline styles on every render, so a parse
        // must only look its keys up: the maps of every property name are built once.
        drop(Css::parse_inline("width: 10px;"));
        let before = builds();
        for _ in 0..50 {
            drop(Css::parse_inline(
                "display: flex; flex-direction: row; align-items: center; min-width: 0px;",
            ));
            drop(Css::parse_inline("margin: 4px; width: 10px; width: nonsense;"));
        }
        drop(crate::parser2::new_from_str(
            "@keyframes spin { from { opacity: 0; } to { opacity: 1; } } .a { color: red; }",
        ));
        assert_eq!(builds() - before, 0, "the property-name maps were built again by a parse");
    }
}

#[cfg(test)]
#[path = "parser2_test.rs"]
mod parser2_test;
